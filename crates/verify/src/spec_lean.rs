//! Lean export of specs (`--emit-lean-spec OUT.lean`).
//!
//! Writes each contract's specs as a Lean module over the spec language of solidity-lean's
//! `SolidCore.Spec` (`Syntax.lean`), whose `Semantics.lean` and `Contract.lean` give a spec its
//! meaning over the calls and observables SolidCore, solar's IRs and EthLib share: a function's
//! `Pre` and `Post` over the pre- and post-storage, the return data and the success flag. The
//! module binds the specs to a manifest: the source path and its sha256, the compiler and options
//! the bytecode was built with, and the bytecode's sha256.
//!
//! The export resolves every state variable a spec reads to its storage slot and byte offset,
//! with Solidity's layout rules (declaration order, bases first, value types packed into a slot),
//! so a spec's meaning is over the raw slots the bytecode reads and writes. Mapping entries,
//! dynamic array elements and struct fields become `Place`s whose slots Lean computes with
//! keccak256, as Solidity does.
//!
//! Every construct the export does not translate is an error and nothing is written: a spec is
//! never dropped or weakened. Not exported: casts, member calls and builtins other than
//! `msg.sender`, `msg.value`, `block.timestamp` and `this`, shifts by a computed amount
//! (solar-verify encodes them through a table that differs from `2 ^ k` past 255), `~`, strings and
//! dynamic bytes, mappings with `bytesN` keys (left-aligned in the hashed word, which
//! solar-verify's `uintN` model of `bytesN` does not show), arrays of structs, `@custom:check`
//! (enforced only by `--instrument`, which changes the bytecode), spec functions whose body is
//! neither a single return nor straight-line code (see `Cx::straight_line`), and ensures that read
//! a reference parameter the body writes (a memory struct or array, whose final contents no
//! observable shows). An ensures that reads a value parameter the body reassigns reads the
//! argument as the caller passed it, as solar-verify's postconditions do (`Vc::spec_exit_env`):
//! it is exported as `.arg`.
//!
//! Loop invariants, asserts, assumes and lemma uses are statement-level proof steps: they are not
//! part of a function's external spec and are not exported; the trusted ones (`@custom:assume`,
//! `@custom:trusted`) are listed in the module's `trusted`. A contract with ghost variables also
//! gets `C_ghostSets`: each function's ghost updates, when they are straight-line code at the top
//! of its body that reads only arguments, the environment, ghosts and literals (see
//! `Cx::ghost_sets`), and `C_ghostRefused`: every other function with ghost code, with why. A
//! constructor with specs gets `C_ctor` (its parameters' types, requires, ensures and succeeds-if)
//! or `C_ctorRefused`, with why.
use crate::{
    hir::{Meaning, Names, TypeKind as DeclKind},
    prog::{Contract, EnumMember, Func, Program, Spec, StateVar},
    ty::{Ty, parse_ty_text},
    walk,
};
use solar_parse::{
    ast::{
        self, BinOpKind, ElementaryType, Expr, ExprKind, IndexKind, ItemKind, LitKind, SourceUnit,
        Stmt, StmtKind, TypeKind, UnOpKind,
    },
    interface::{Span, SpannedOption, data_structures::map::FxHashMap},
};
use std::fmt::Write;

/// What the manifest records besides the source.
pub(crate) struct Opts {
    /// The Lean namespace of the module.
    pub module: String,
    /// The source path, as given.
    pub source: String,
    pub source_sha256: String,
    /// The compiler that built the bytecode, with its version and commit.
    pub compiler: String,
    pub options: Vec<String>,
    pub bytecode_sha256: String,
}

type R<T> = Result<T, (Span, String)>;

/// Where a state variable lives.
#[derive(Clone, Debug)]
struct Slot {
    slot: u64,
    /// Byte offset in the slot, from the least significant byte.
    offset: u32,
    ty: Ty,
}

/// Bytes a value type takes in storage, or `None` for a type that takes whole slots.
fn value_bytes(ty: &Ty) -> Option<u32> {
    match ty {
        Ty::Bool => Some(1),
        Ty::Uint(n) | Ty::Int(n) => Some(u32::from(*n) / 8),
        Ty::Addr | Ty::Contract(_) => Some(20),
        Ty::Bytes(n) => Some(u32::from(*n) / 8),
        Ty::Enum(_, k) if *k <= 256 => Some(1),
        _ => None,
    }
}

/// Lays out a list of types from slot 0 with Solidity's rules: a value type packs into the
/// current slot when it fits, anything else starts a new slot and so does what follows it.
/// Returns each item's slot and offset, and the number of slots taken.
fn pack(p: &Program<'_>, tys: &[Ty], sp: Span) -> R<(Vec<(u64, u32)>, u64)> {
    let (mut slot, mut off) = (0u64, 0u32);
    let mut out = vec![];
    for ty in tys {
        if let Some(n) = value_bytes(ty) {
            if off + n > 32 {
                slot += 1;
                off = 0;
            }
            out.push((slot, off));
            off += n;
        } else {
            if off > 0 {
                slot += 1;
                off = 0;
            }
            out.push((slot, 0));
            slot += slots_of(p, ty, sp)?;
        }
    }
    Ok((out, if off > 0 { slot + 1 } else { slot }))
}

/// Slots a type takes.
fn slots_of(p: &Program<'_>, ty: &Ty, sp: Span) -> R<u64> {
    Ok(match ty {
        Ty::Map(..) | Ty::Arr(_, None) | Ty::Opaque => 1,
        Ty::Struct(n) => {
            let fields = p.struct_fields(n).ok_or((sp, format!("unknown struct `{n}`")))?;
            let tys: Vec<Ty> = fields.iter().map(|f| f.1.clone()).collect();
            pack(p, &tys, sp)?.1
        }
        Ty::Arr(e, Some(n)) => match value_bytes(e) {
            Some(b) if b <= 16 => n.div_ceil(u64::from(32 / b)),
            _ => n * slots_of(p, e, sp)?,
        },
        _ if value_bytes(ty).is_some() => 1,
        _ => return Err((sp, format!("no storage layout for `{}`", ty.name()))),
    })
}

/// A Lean `Ty`.
fn lean_ty(ty: &Ty, sp: Span) -> R<String> {
    Ok(match ty {
        Ty::Bool => ".bool".into(),
        Ty::Uint(n) => format!("(.uint {n})"),
        Ty::Int(n) => format!("(.int {n})"),
        Ty::Addr | Ty::Contract(_) => ".address".into(),
        // A `bytesN` value as storage holds it: its N bytes read as an unsigned number.
        Ty::Bytes(n) => format!("(.fixedBytes {})", n / 8),
        Ty::Enum(_, k) => format!("(.enum {k})"),
        Ty::Lit => ".math".into(),
        _ => return Err((sp, format!("values of type `{}` are not exported", ty.name()))),
    })
}

/// The ABI type of a parameter or return value: `bytesN` is left-aligned, unlike `uintN`.
fn abi_ty<'a>(p: &Program<'a>, v: &'a ast::VariableDefinition<'a>, sp: Span) -> R<String> {
    if let TypeKind::Elementary(ElementaryType::FixedBytes(n)) = &v.ty.kind {
        return Ok(format!("(.fixedBytes {})", n.bytes()));
    }
    let ty = crate::vc::ty_of(p, &[], &v.ty);
    if let Ty::Int(n) | Ty::Uint(n) = ty
        && n % 8 != 0
    {
        return Err((sp, format!("integer width {n} is not exported")));
    }
    lean_ty(&ty, sp)
}

/// Whether a type has a `bytesN` mapping key anywhere.
fn bytes_key(t: &ast::Type<'_>) -> bool {
    match &t.kind {
        TypeKind::Mapping(m) => {
            matches!(m.key.kind, TypeKind::Elementary(ElementaryType::FixedBytes(_)))
                || bytes_key(&m.value)
        }
        TypeKind::Array(a) => bytes_key(&a.element),
        _ => false,
    }
}

/// A translated spec expression: a value, a storage location not yet read, or a ghost variable
/// with the keys applied so far.
enum Val {
    Term(String),
    Place { place: String, offset: String, ty: Ty },
    Ghost { name: String, keys: Vec<String>, ty: Ty },
}

/// An operand of a bit operator, as solar-verify's spec evaluation sees it (see `Cx::signed_bits`).
enum BitOperand {
    /// A value of a declared type.
    Typed(Ty),
    /// An untyped value (a literal, or arithmetic): `neg` when its term is written negated.
    Untyped { neg: bool },
}

/// A parameter or return value of the function whose spec is exported, by position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Local {
    Arg(usize),
    Ret(usize),
}

/// Why a name is refused when its spelling and the compiler disagree on what it names.
/// A state variable's source name (several of one name are keyed by declaration, see
/// `Contract::shared`).
fn shown<'s>(s: &'s StateVar<'_>) -> &'s str {
    Names::display(&s.name)
}

fn disagree(n: &str) -> String {
    format!(
        "`{n}` names one declaration by its spelling and another as the compiler resolves it where the spec is written"
    )
}

/// One spec function the specs call.
struct SpecFnOut {
    name: String,
    params: Vec<(String, String)>,
    ret: String,
    body: String,
    opaque: bool,
    /// Its value is a keccak256 term, directly or through a spec function it calls.
    hashes: bool,
}

struct Cx<'p, 'a> {
    p: &'p Program<'a>,
    c: &'p Contract<'a>,
    /// The storage slot of each of `c.state`'s variables, by position (None: not in storage).
    layout: &'p [Option<Slot>],
    bytes_keys: &'p [String],
    /// The function whose spec this is, if any.
    f: Option<&'p Func<'a>>,
    /// Names bound by quantifiers and spec function parameters.
    bound: Vec<String>,
    /// The type of each of `bound`'s names, in order.
    bound_tys: Vec<Ty>,
    /// The quantifier binders in scope with their types, outermost first.
    quants: Vec<(String, Ty)>,
    /// Exporting a ghost update's right side, which may not read storage.
    ghost_rhs: bool,
    /// Inside a spec function's body: its parameters are bound names, and the function's own
    /// parameters and returns are out of scope.
    in_fn: bool,
    /// The term being exported holds positively in an ensures: the whole ensures, an operand of
    /// its `&&`, or the consequent of its `==>`.
    hash_pos: bool,
    /// The term being exported is a whole side of an equation `hash_pos` holds, or a spec
    /// function's whole value: the one place a keccak256 term is exported (see `keccak_side`).
    hash_side: bool,
    /// The spec function body being exported has a keccak256 term (or a call of a spec function
    /// that has one) as its value.
    hashed: bool,
    /// Inside a straight-line spec function body: each local (or reassigned parameter) declared
    /// with its name at the span, with the term of its value there, innermost last.
    lets: Vec<(String, Span, String, Ty)>,
    allow_old: bool,
    allow_result: bool,
    fns: Vec<SpecFnOut>,
    visiting: Vec<String>,
    /// The contract whose declarations the spec being exported is written in (None: at file
    /// level). Its names resolve there, as Solidity resolves that contract's code: an enum (see
    /// `Program::enum_member`), a global, a state variable or a spec function. A state variable
    /// is then read in `c`'s layout, which must have that same variable under that name, and any
    /// name that resolves differently in `c` is refused (see `state_var`).
    scope: Option<String>,
    /// The file-level constants' declarations: the state a spec written at file level sees.
    file_consts: &'p [Span],
    /// The compiler's names for the program (None: name mode, every name by its spelling).
    names: Option<&'p Names>,
    /// Where the spec being exported is written (its NatSpec tag, or a spec function's header):
    /// with `scope`, the declarations the compiler resolves its names in.
    at: Span,
}

fn paren(s: &str) -> String {
    format!("({s})")
}

fn bin(op: &str, a: &str, b: &str) -> String {
    format!(".bin .{op} {} {}", paren(a), paren(b))
}

impl<'p, 'a> Cx<'p, 'a> {
    fn value(&self, v: Val, sp: Span) -> R<String> {
        match v {
            Val::Term(t) => Ok(t),
            Val::Place { place, offset, ty } => {
                let n = value_bytes(&ty).ok_or((
                    sp,
                    format!(
                        "a spec reads `{}` as a whole; only value types are exported",
                        ty.name()
                    ),
                ))?;
                Ok(format!(".load {} {} {n} {}", paren(&place), paren(&offset), lean_ty(&ty, sp)?))
            }
            Val::Ghost { name, keys, ty } => {
                if matches!(ty, Ty::Map(..) | Ty::Arr(..) | Ty::Struct(_)) {
                    return Err((sp, format!("ghost `{name}` read as a whole")));
                }
                let keys: Vec<String> = keys.iter().map(|k| paren(k)).collect();
                Ok(format!(".ghost {name:?} [{}]", keys.join(", ")))
            }
        }
    }

    fn term(&mut self, e: &'a Expr<'a>) -> R<String> {
        let v = self.expr(e)?;
        self.value(v, e.span)
    }

    /// The literal term a constant's initializer `e` folds to, as solar-verify evaluates it: a
    /// number literal; keccak256 of bytes the source gives, the real hash (`known_hash`); or
    /// arithmetic over number literals, folded exactly as solc does (`Vc::lit_fold`), when the
    /// value is an integer. None for anything else.
    fn const_lit(e: &Expr<'_>) -> Option<String> {
        if let Some(v) = Self::lit_u64(e) {
            return Some(format!(".lit {v}"));
        }
        if let ExprKind::Call(c, args) = &e.peel_parens().kind
            && matches!(&c.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == "keccak256")
        {
            let argv: Vec<&Expr<'_>> = args.exprs().collect();
            return Self::known_hash(&argv).map(|h| format!(".lit {h}"));
        }
        let (n, d) = crate::vc::Vc::lit_fold(e)?;
        if d != num_bigint::BigInt::from(1) {
            return None;
        }
        Some(if n < num_bigint::BigInt::from(0) {
            format!(".un .neg (.lit {})", -n)
        } else {
            format!(".lit {n}")
        })
    }

    /// The value of `keccak256(argv)` when its one argument is bytes the source gives (a string
    /// or hex literal, its `bytes` or `string` conversion, or `abi.encodePacked` of such:
    /// `Vc::known_bytes`): the real hash, as a word.
    fn known_hash(argv: &[&Expr<'_>]) -> Option<num_bigint::BigInt> {
        let [a] = argv else { return None };
        let bytes = crate::vc::Vc::known_bytes(a)?;
        let h = alloy_primitives::keccak256(&bytes);
        Some(num_bigint::BigInt::from_bytes_be(num_bigint::Sign::Plus, h.as_slice()))
    }

    fn lit_u64(e: &Expr<'_>) -> Option<u64> {
        match &e.kind {
            ExprKind::Lit(l, _) => match &l.kind {
                LitKind::Number(n) => u64::try_from(*n).ok(),
                _ => None,
            },
            ExprKind::Tuple(xs) if xs.len() == 1 => match &xs[0] {
                SpannedOption::Some(x) => Self::lit_u64(x),
                SpannedOption::None(_) => None,
            },
            _ => None,
        }
    }

    /// What the compiler says `n`, written at `sp` in the spec being exported, means where the
    /// spec is written, when no local of the spec's site has the name: in a spec function's body
    /// (code) the variable or type the identifier resolves to, in a spec (NatSpec text, which has
    /// no HIR) what the name means in the declarations of `scope`. None where the compiler has no
    /// answer (name mode, a name no table holds): the name is then resolved by its spelling.
    fn means(&self, n: &str, sp: Span) -> Option<Meaning> {
        let names = self.names?;
        if self.in_fn {
            if let Some(d) = names.decl_of(sp) {
                return Some(match names.var(d) {
                    Some(v) if v.global => Meaning::Var(d),
                    _ => Meaning::Other,
                });
            }
            return names.type_ref(sp).map(Meaning::Type);
        }
        names.in_scope(self.scope.as_deref(), self.at, n).cloned()
    }

    /// The parameter or return value of `f` that `n` names in its spec: by name, which must be
    /// the declaration the compiler's scope of the spec's site gives, where it has one.
    fn local_of(&self, f: &Func<'a>, n: &str, sp: Span) -> R<Option<Local>> {
        let by = f
            .params
            .iter()
            .position(|p| p.0 == n)
            .map(Local::Arg)
            .or_else(|| f.rets.iter().position(|r| r.0 == n).map(Local::Ret));
        let Some(names) = self.names.filter(|ns| ns.sees(sp)) else { return Ok(by) };
        let at = |vars: &[ast::VariableDefinition<'_>], d: Span| {
            vars.iter().position(|v| v.name.is_some_and(|x| x.span == d))
        };
        let hir = match names.spec_decl(sp, n) {
            None => None,
            Some(d) => Some(
                at(f.item.header.parameters.vars, d)
                    .map(Local::Arg)
                    .or_else(|| {
                        f.item.header.returns.as_ref().and_then(|r| at(r.vars, d)).map(Local::Ret)
                    })
                    .ok_or((sp, disagree(n)))?,
            ),
        };
        if hir != by {
            return Err((sp, disagree(n)));
        }
        Ok(by)
    }

    fn ident(&mut self, n: &str, sp: Span) -> R<Val> {
        if self.in_fn
            && let Some((_, d, t, _)) = self.lets.iter().rev().find(|(m, ..)| m == n)
        {
            // The local the compiler resolves the name to, where it has an answer.
            if let Some(names) = self.names
                && names.decl_of(sp).is_some_and(|u| u != *d)
            {
                return Err((sp, disagree(n)));
            }
            return Ok(Val::Term(t.clone()));
        }
        if self.bound.iter().rev().any(|b| b == n) {
            // A spec function's parameter, in its body, is the parameter the compiler resolves.
            if self.in_fn && matches!(self.means(n, sp), Some(Meaning::Var(_))) {
                return Err((sp, disagree(n)));
            }
            return Ok(Val::Term(format!(".var {n:?}")));
        }
        if !self.in_fn
            && let Some(f) = self.f
        {
            match self.local_of(f, n, sp)? {
                Some(Local::Arg(i)) => return Ok(Val::Term(format!(".arg {i}"))),
                Some(Local::Ret(i)) => {
                    if !self.allow_result {
                        return Err((sp, format!("return value `{n}` outside a postcondition")));
                    }
                    return Ok(Val::Term(format!(".ret {i}")));
                }
                None => {}
            }
            if n == "result" {
                if !self.allow_result || f.rets.len() != 1 {
                    return Err((
                        sp,
                        "`result` needs a postcondition of a function with one return value".into(),
                    ));
                }
                return Ok(Val::Term(".ret 0".into()));
            }
        }
        if self.ghost_rhs && n == "__time" {
            return Err((sp, "a ghost update reads `__time`, which is state".into()));
        }
        match n {
            "__time" => return Ok(Val::Term(".env .time".into())),
            "this" => return Ok(Val::Term(".env .self".into())),
            _ => {}
        }
        if let Some(sv) = self.state_var(n, sp)? {
            if self.ghost_rhs && sv.ghost_decl.is_none() && !sv.constant {
                return Err((sp, format!("a ghost update reads storage `{n}`")));
            }
            if sv.ghost_decl.is_some() {
                return Ok(Val::Ghost { name: n.into(), keys: vec![], ty: sv.ty.clone() });
            }
            if sv.ghost {
                return Err((sp, format!("model variable `{n}` is not exported")));
            }
            if sv.constant {
                // solar-verify holds a `bytesN` value narrower than 32 bytes as an integer of its
                // own width and right-pads it to compare it with a wider one (`Vc::widen_pair`),
                // which a literal does not carry: `bytes9` 0x01.. and `bytes32` 0x01.. are equal
                // there and unequal literals here.
                if let Ty::Bytes(w) = sv.ty
                    && w < 256
                {
                    return Err((
                        sp,
                        format!(
                            "constant `{n}` of type `bytes{}`, narrower than `bytes32`: solar-verify right-pads it in a comparison with a wider value, which its literal does not show",
                            w / 8
                        ),
                    ));
                }
                if let Some(t) = sv.init.and_then(Self::const_lit) {
                    return Ok(Val::Term(t));
                }
                return Err((sp, format!("constant `{n}` without a literal value")));
            }
            if sv.immutable || sv.transient {
                return Err((sp, format!("`{n}` is immutable or transient: not in storage")));
            }
            if self.bytes_keys.iter().any(|b| b == n) {
                return Err((sp, format!("`{n}` has a `bytesN` mapping key")));
            }
            let s = self.slot(sv).ok_or((sp, format!("no storage slot for `{n}`")))?;
            return Ok(Val::Place {
                place: format!(".slot {}", s.slot),
                offset: format!(".lit {}", s.offset),
                ty: s.ty.clone(),
            });
        }
        Err((sp, format!("unknown name `{n}` in a spec")))
    }

    /// Whether `n` names a bound variable, a parameter, a return value or a state variable where
    /// the spec is written (the names `ident` reads, in its order), which a member access on `n`
    /// then reads rather than a global or an enum. A state variable of that name in `c` but not
    /// where the spec is written (or the reverse) is refused (`state_var`).
    fn shadowed(&self, n: &str, sp: Span) -> R<bool> {
        if self.bound.iter().any(|b| b == n) {
            return Ok(true);
        }
        if !self.in_fn
            && let Some(f) = self.f
            && (self.local_of(f, n, sp)?.is_some() || (n == "result" && self.allow_result))
        {
            return Ok(true);
        }
        Ok(self.state_var(n, sp)?.is_some())
    }

    /// The state variable `n` names where the spec is written, as the compiler resolves it
    /// (`means`): the declaration itself, read in `c`'s layout (a base's private variable and a
    /// derived contract's of the same name each keep their own slot), and checked against the
    /// lookup by name (`state_by_name`), which must name the same declaration whenever it names
    /// one. Where the compiler has no answer, the lookup by name decides.
    fn state_var(&self, n: &str, sp: Span) -> R<Option<&'p StateVar<'a>>> {
        let by = self.state_by_name(n, sp);
        let Some(m) = self.means(n, sp) else { return by };
        match m {
            Meaning::Var(d) => {
                let c = self.c;
                let mut vs = c.state.iter().filter(|v| shown(v) == n && v.span.contains(d));
                let sv = vs.next().ok_or((
                    sp,
                    format!(
                        "`{n}` names a declaration where the spec is written that `{}` holds no state for",
                        c.name
                    ),
                ))?;
                if vs.any(|v| v.span != sv.span) {
                    return Err((sp, disagree(n)));
                }
                match by {
                    // The lookup by name refuses a name it cannot place (two declarations share it,
                    // or it means another variable in `c`): the compiler's declaration stands.
                    Err(_) => Ok(Some(sv)),
                    Ok(Some(b)) if b.span == sv.span => Ok(Some(sv)),
                    Ok(_) => Err((sp, disagree(n))),
                }
            }
            // A ghost variable is the spec language's, which no Solidity declaration names.
            Meaning::Nothing if matches!(by, Ok(Some(b)) if b.ghost_decl.is_some() || b.ghost) => {
                by
            }
            _ => match by {
                Ok(Some(_)) => Err((sp, disagree(n))),
                _ => Ok(None),
            },
        }
    }

    /// The index of member `m` of the enum declared with name span `d`.
    fn enum_index(&self, d: Span, b: &str, m: &str, sp: Span) -> R<usize> {
        let names = self.names.ok_or((sp, disagree(b)))?;
        let td = names.type_decl(d).ok_or((sp, disagree(b)))?;
        let mut ds =
            self.p.enum_decls.iter().filter(|e| e.name == td.name && e.container == td.container);
        let e = ds.next().ok_or((sp, disagree(b)))?;
        if ds.next().is_some() || e.imported {
            return Err((sp, format!("enum `{b}` is declared in an imported file")));
        }
        e.variants
            .iter()
            .position(|v| v == m)
            .ok_or((sp, format!("enum `{b}` has no member `{m}`")))
    }

    /// The state variable `n` names where the spec is written (`scope`: that contract's state,
    /// its bases' included; at file level, the file's constants), which the export then reads in
    /// `c`'s layout. That is sound only when `c`'s variable of that name, the one `layout` and
    /// `c.state` give, is the same declaration; otherwise (a variable `c` alone declares, such as
    /// a derived contract's `S Color` or `S msg`, or a constant of `c` that shadows a file-level
    /// one) the name means one thing where the spec is written and another in `c`, and is refused.
    ///
    /// A name two declarations of the hierarchy share (a base's private variable and a derived
    /// contract's of the same name, which Solidity allows) is refused in either contract: which
    /// one it means depends on where it is written, which this lookup does not model.
    fn state_by_name(&self, n: &str, sp: Span) -> R<Option<&'p StateVar<'a>>> {
        let c = self.c;
        let target = unique_state(c, n, self.file_consts, sp)?;
        let here = match self.scope.as_deref() {
            Some(s) if s == c.name => return Ok(target),
            Some(s) => {
                let d = self
                    .p
                    .contract(s)
                    .ok_or((sp, format!("no contract `{s}` to resolve `{n}` in")))?;
                unique_state(d, n, self.file_consts, sp)?
            }
            None => c.state.iter().find(|v| shown(v) == n && self.file_consts.contains(&v.span)),
        };
        match (here, target) {
            (None, None) => Ok(None),
            (Some(a), Some(b)) if a.span == b.span => Ok(Some(b)),
            _ => {
                let what = |v: Option<&StateVar<'_>>| match v {
                    None => "no state variable",
                    Some(_) => "a state variable",
                };
                let what_there = match (here, target) {
                    (Some(_), Some(_)) => "another state variable",
                    _ => what(target),
                };
                Err((
                    sp,
                    format!(
                        "`{n}` names {} where the spec is written ({}) but {what_there} in `{}`",
                        what(here),
                        self.scope
                            .as_deref()
                            .map_or("at file level".to_string(), |s| format!("in `{s}`")),
                        c.name
                    ),
                ))
            }
        }
    }

    /// The slot of `sv`, a variable of `c.state`: the slot of that declaration, not of another
    /// of the same name.
    fn slot(&self, sv: &StateVar<'a>) -> Option<&'p Slot> {
        let i = self.c.state.iter().position(|v| std::ptr::eq(v, sv))?;
        self.layout.get(i)?.as_ref()
    }

    /// What `b.m` is in the declarations of `scope` when `b` is no variable there: an enum
    /// member's index, a supported global, or why it is refused (None: neither an enum nor a global
    /// there).
    fn member_in(&self, scope: Option<&str>, b: &str, m: &str) -> Option<Result<String, String>> {
        match self.p.enum_member(scope, b, m) {
            // An enum member, such as `Color.Blue`, is its index: the value `(.enum k)` reads
            // from storage.
            EnumMember::Index(i) => return Some(Ok(format!(".lit {i}"))),
            EnumMember::Refused(why) => return Some(Err(why)),
            EnumMember::NotVisible => {}
        }
        Self::global(b, m)
    }

    /// The supported global `b.m`, or why it is refused (None: `b` is no such global).
    fn global(b: &str, m: &str) -> Option<Result<String, String>> {
        match (b, m) {
            ("msg", "sender") => Some(Ok(".env .sender".into())),
            ("msg", "value") => Some(Ok(".env .value".into())),
            ("block", "timestamp") => Some(Ok(".env .timestamp".into())),
            ("msg" | "block" | "tx", _) => Some(Err(format!("`{b}.{m}` not exported"))),
            _ => None,
        }
    }

    fn index(&mut self, b: Val, key: String, sp: Span) -> R<Val> {
        Ok(match b {
            Val::Ghost { name, mut keys, ty: Ty::Map(_, v) } => {
                keys.push(key);
                Val::Ghost { name, keys, ty: *v }
            }
            Val::Place { place, ty: Ty::Map(kt, v), .. } => {
                if value_bytes(&kt).is_none() {
                    return Err((sp, format!("mapping key of type `{}` not exported", kt.name())));
                }
                Val::Place {
                    place: format!(".entry {} {}", paren(&place), paren(&key)),
                    offset: ".lit 0".into(),
                    ty: *v,
                }
            }
            Val::Place { place, ty: Ty::Arr(e, len), .. } => {
                if matches!(*e, Ty::Struct(_)) {
                    return Err((sp, "arrays of structs are not exported".into()));
                }
                match value_bytes(&e) {
                    Some(n) if n <= 16 => {
                        let per = 32 / n;
                        let lit = |v: u32| format!(".lit {v}");
                        let offset = bin("mul", &bin("mod", &key, &lit(per)), &lit(n));
                        let place = match len {
                            None => format!(".packedElem {} {} {per}", paren(&place), paren(&key)),
                            Some(_) => format!(
                                ".offset {} {}",
                                paren(&place),
                                paren(&bin("div", &key, &lit(per)))
                            ),
                        };
                        Val::Place { place, offset, ty: *e }
                    }
                    _ => {
                        let s = slots_of(self.p, &e, sp)?;
                        let place = match len {
                            None => format!(".elem {} {} {s}", paren(&place), paren(&key)),
                            Some(_) => format!(
                                ".offset {} {}",
                                paren(&place),
                                paren(&bin("mul", &key, &format!(".lit {s}")))
                            ),
                        };
                        Val::Place { place, offset: ".lit 0".into(), ty: *e }
                    }
                }
            }
            _ => return Err((sp, "indexing not exported".into())),
        })
    }

    fn expr(&mut self, e: &'a Expr<'a>) -> R<Val> {
        let sp = e.span;
        // Only the nodes below that pass them on keep an equation's side and the polarity.
        let (hpos, hside) =
            (std::mem::take(&mut self.hash_pos), std::mem::take(&mut self.hash_side));
        Ok(match &e.kind {
            ExprKind::Lit(l, _) => match &l.kind {
                LitKind::Number(n) => Val::Term(format!(".lit {n}")),
                LitKind::Bool(b) => Val::Term(format!(".lit {}", u8::from(*b))),
                _ => return Err((sp, "literal not exported".into())),
            },
            ExprKind::Ident(i) => self.ident(i.as_str(), sp)?,
            ExprKind::Tuple(xs) if let [SpannedOption::Some(x)] = &xs[..] => {
                (self.hash_pos, self.hash_side) = (hpos, hside);
                self.expr(x)?
            }
            ExprKind::Ternary(c, a, b) => {
                let (c, a, b) = (self.term(c)?, self.term(a)?, self.term(b)?);
                Val::Term(format!(".ite {} {} {}", paren(&c), paren(&a), paren(&b)))
            }
            ExprKind::Unary(op, x) => {
                let t = self.term(x)?;
                match op.kind {
                    UnOpKind::Not => Val::Term(format!(".un .not {}", paren(&t))),
                    UnOpKind::Neg => Val::Term(format!(".un .neg {}", paren(&t))),
                    k => return Err((sp, format!("operator `{}` not exported", k.to_str()))),
                }
            }
            ExprKind::Binary(l, op, r) => {
                use BinOpKind::*;
                if matches!(op.kind, Shl | Shr) {
                    let k = Self::lit_u64(r)
                        .ok_or((sp, "shift by a computed amount is not exported".to_string()))?;
                    // solar-verify takes a literal amount only up to u32::MAX: past it, `<<` is
                    // an uninterpreted function and `>>` reads 2^k as 2^256 (`Vc::arith`).
                    if u32::try_from(k).is_err() {
                        return Err((
                            sp,
                            format!("shift by {k}, past 2^32: solar-verify does not compute it"),
                        ));
                    }
                    // solar-verify writes `x << k` of a signed `x` (an `intN` value, or an
                    // untyped one written negated) as the unbounded `x * 2^k`, and of any other
                    // as that product modulo 2^256, which is the spec language's `.shl`
                    // (`Vc::arith`). `>>` is floor division by 2^k either way.
                    let signed = if op.kind == Shl {
                        match self.bit_operand(l)? {
                            Some(BitOperand::Typed(ty)) => matches!(ty, Ty::Int(_)),
                            Some(BitOperand::Untyped { neg }) => neg,
                            None => {
                                return Err((
                                    sp,
                                    "shift of an operand whose type the export cannot tell (its sign decides how solar-verify reads it)".into(),
                                ));
                            }
                        }
                    } else {
                        false
                    };
                    let t = self.term(l)?;
                    if signed {
                        // 2^k as a literal for a word's shifts, else as a power (never built).
                        let p = if k < 256 {
                            format!(".lit {}", crate::ty::pow2(k as u32))
                        } else {
                            bin("pow", ".lit 2", &format!(".lit {k}"))
                        };
                        return Ok(Val::Term(bin("mul", &t, &p)));
                    }
                    let f = if op.kind == Shl { "shl" } else { "shr" };
                    return Ok(Val::Term(format!(".{f} {} {k}", paren(&t))));
                }
                let name = match op.kind {
                    Add => "add",
                    Sub => "sub",
                    Mul => "mul",
                    Div => "div",
                    Rem => "mod",
                    Pow => "pow",
                    BitAnd => "band",
                    BitOr => "bor",
                    BitXor => "bxor",
                    Eq => "eq",
                    Ne => "ne",
                    Lt => "lt",
                    Le => "le",
                    Gt => "gt",
                    Ge => "ge",
                    And => "and",
                    Or => "or",
                    k => return Err((sp, format!("operator `{}` not exported", k.to_str()))),
                };
                // solar-verify right-pads the narrower of two `bytesN` operands of a comparison
                // to the wider width (`Vc::widen_pair`); the spec language compares their values
                // as they are, each its own width.
                // An operand of a positive `&&` holds positively; a side of a positive `==` may be
                // a keccak256 term.
                let pass = match op.kind {
                    And => (hpos, false),
                    Eq => (false, hpos),
                    _ => (false, false),
                };
                (self.hash_pos, self.hash_side) = pass;
                let va = self.expr(l)?;
                let pa = Self::place_ty(&va);
                let a = self.value(va, l.span)?;
                (self.hash_pos, self.hash_side) = pass;
                let vb = self.expr(r)?;
                let pb = Self::place_ty(&vb);
                let b = self.value(vb, r.span)?;
                // An operand whose type the export cannot tell may be a `bytesN` of another
                // width: refused unless the other operand is no `bytesN`.
                if matches!(op.kind, Eq | Ne | Lt | Le | Gt | Ge) {
                    let ta = self.cmp_ty(l).or(pa.map(BitOperand::Typed));
                    let tb = self.cmp_ty(r).or(pb.map(BitOperand::Typed));
                    let bytes = |t: &Option<BitOperand>| match t {
                        Some(BitOperand::Typed(Ty::Bytes(w))) => Some(Some(*w)),
                        Some(_) => None,
                        None => Some(None),
                    };
                    let why = match (bytes(&ta), bytes(&tb)) {
                        (Some(Some(a)), Some(Some(b))) if a != b => {
                            Some(format!("comparison of `bytes{}` with `bytes{}`", a / 8, b / 8))
                        }
                        (Some(Some(w)), Some(None)) | (Some(None), Some(Some(w))) => Some(format!(
                            "comparison of `bytes{}` with a value whose type the export cannot tell",
                            w / 8
                        )),
                        (Some(None), Some(None)) => Some(
                            "comparison of two values whose types the export cannot tell".into(),
                        ),
                        _ => None,
                    };
                    if let Some(why) = why {
                        return Err((
                            sp,
                            format!(
                                "{why}: solar-verify right-pads the narrower of two `bytesN` operands, which the spec language does not"
                            ),
                        ));
                    }
                }
                let t = bin(name, &a, &b);
                if matches!(op.kind, BitAnd | BitOr | BitXor) {
                    return Ok(Val::Term(self.signed_bits(l, r, t, sp)?));
                }
                Val::Term(t)
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                if let ExprKind::TypeCall(t) = &base.kind
                    && let TypeKind::Elementary(ElementaryType::UInt(n)) = &t.kind
                {
                    // `type(uintN).max` and `.min`: the type's bounds.
                    return match m {
                        "max" => Ok(Val::Term(format!(
                            ".lit {}",
                            crate::ty::pow2(u32::from(n.bits())) - 1
                        ))),
                        "min" => Ok(Val::Term(".lit 0".into())),
                        _ => Err((sp, format!("member `.{m}` of a type not exported"))),
                    };
                }
                // A name a variable shadows where the spec is written reads that variable, below.
                // Otherwise an enum visible there comes first, as in Solidity, then the globals.
                if let ExprKind::Ident(b) = &base.kind
                    && !self.shadowed(b.as_str(), base.span)?
                {
                    let b = b.as_str();
                    // What the compiler resolves `b` to where the spec is written decides, with
                    // that meaning in every contract that inherits the spec; the lookup by name
                    // must not say otherwise.
                    let scope = self.scope.as_deref();
                    match self.means(b, base.span) {
                        None => {}
                        Some(Meaning::Type(d))
                            if self
                                .names
                                .and_then(|ns| ns.type_decl(d))
                                .is_some_and(|t| t.kind == DeclKind::Enum) =>
                        {
                            let t = format!(".lit {}", self.enum_index(d, b, m, sp)?);
                            return match self.member_in(scope, b, m) {
                                Some(Ok(u)) if u != t => Err((sp, disagree(b))),
                                None => Err((sp, disagree(b))),
                                _ => Ok(Val::Term(t)),
                            };
                        }
                        Some(Meaning::Builtin(g)) if g == b => {
                            if let EnumMember::Index(_) = self.p.enum_member(scope, b, m) {
                                return Err((sp, disagree(b)));
                            }
                            match Self::global(b, m) {
                                Some(Ok(t)) => return Ok(Val::Term(t)),
                                Some(Err(why)) => return Err((sp, why)),
                                None => {}
                            }
                        }
                        Some(_) => {
                            if let Some(Ok(_)) = self.member_in(scope, b, m) {
                                return Err((sp, disagree(b)));
                            }
                        }
                    }
                    match self.member_in(self.scope.as_deref(), b, m) {
                        Some(Ok(t)) => {
                            // A spec inherited from a base is exported for `c` too: refused when
                            // `b.m` means something else there (an enum `c`'s hierarchy declares
                            // over a global, or another enum member's index).
                            let c = self.c.name.as_str();
                            if self.scope.as_deref() != Some(c) {
                                let there = self.member_in(Some(c), b, m);
                                if there.as_ref().is_none_or(|x| x.as_ref() != Ok(&t)) {
                                    return Err((
                                        sp,
                                        format!(
                                            "`{b}.{m}` means `{t}` where the spec is written but not in `{c}`"
                                        ),
                                    ));
                                }
                            }
                            return Ok(Val::Term(t));
                        }
                        Some(Err(why)) => return Err((sp, why)),
                        None => {}
                    }
                    // An enum declared where this spec cannot see it, such as in another contract.
                    if let Some(d) = self.p.enum_decls.iter().find(|d| d.name == b) {
                        let at = d
                            .container
                            .as_deref()
                            .map_or("at file level".to_string(), |c| format!("in `{c}`"));
                        let here = self
                            .scope
                            .as_deref()
                            .map_or("at file level".to_string(), |c| format!("in `{c}`"));
                        return Err((
                            sp,
                            format!("enum `{b}` is declared {at}, not visible {here}"),
                        ));
                    }
                }
                match self.expr(base)? {
                    Val::Place { place, ty: Ty::Arr(_, None), .. } if m == "length" => {
                        Val::Term(format!(".len {}", paren(&place)))
                    }
                    Val::Place { place, ty: Ty::Struct(sn), .. } => {
                        let fields = self
                            .p
                            .struct_fields(&sn)
                            .ok_or((sp, format!("unknown struct `{sn}`")))?
                            .clone();
                        let tys: Vec<Ty> = fields.iter().map(|f| f.1.clone()).collect();
                        let (pos, _) = pack(self.p, &tys, sp)?;
                        let i = fields
                            .iter()
                            .position(|f| f.0 == m)
                            .ok_or((sp, format!("no field `{m}` in `{sn}`")))?;
                        let (slot, off) = pos[i];
                        Val::Place {
                            place: format!(".offset {} (.lit {slot})", paren(&place)),
                            offset: format!(".lit {off}"),
                            ty: tys[i].clone(),
                        }
                    }
                    _ => return Err((sp, format!("member `.{m}` not exported"))),
                }
            }
            ExprKind::Index(base, IndexKind::Index(Some(k))) => {
                let b = self.expr(base)?;
                let key = self.term(k)?;
                self.index(b, key, sp)?
            }
            ExprKind::Call(callee, args) => {
                if let ExprKind::Type(t) = &callee.kind {
                    // A conversion of a literal that fits the target type, such as
                    // `address(0)`, is the literal's value; any other is `conversion`'s.
                    let bits = match &t.kind {
                        TypeKind::Elementary(ElementaryType::Address(_)) => 160,
                        TypeKind::Elementary(ElementaryType::UInt(n)) => u32::from(n.bits()),
                        TypeKind::Elementary(ElementaryType::Int(_)) => 0,
                        _ => return Err((sp, "conversion not exported".into())),
                    };
                    let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                    let [a] = argv[..] else { return Err((sp, "conversion not exported".into())) };
                    if bits > 0
                        && let Some(v) = Self::lit_u64(a)
                        && (bits >= 64 || v < (1u64 << bits))
                    {
                        return Ok(Val::Term(format!(".lit {v}")));
                    }
                    return Ok(Val::Term(self.conversion(t, a, sp)?));
                }
                let ExprKind::Ident(fname) = &callee.kind else {
                    return Err((sp, "call not exported".into()));
                };
                let n = fname.as_str();
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                if n == "old" && argv.len() == 1 {
                    if !self.allow_old {
                        return Err((sp, "`old` outside a postcondition".into()));
                    }
                    let t = self.term(argv[0])?;
                    return Ok(Val::Term(format!(".old {}", paren(&t))));
                }
                if n == "__implies" && argv.len() == 2 {
                    let a = self.term(argv[0])?;
                    self.hash_pos = hpos;
                    let b = self.term(argv[1])?;
                    return Ok(Val::Term(bin("implies", &a, &b)));
                }
                if let Some(idx) = n.strip_prefix("__q").and_then(|i| i.parse::<usize>().ok()) {
                    let q = self.p.quants[idx].clone();
                    let mut tys = vec![];
                    for (tytxt, name) in &q.binders {
                        let ty =
                            parse_ty_text(tytxt).ok_or((sp, format!("binder type `{tytxt}`")))?;
                        tys.push((name.clone(), lean_ty(&ty, sp)?));
                        self.bound.push(name.clone());
                        self.bound_tys.push(ty.clone());
                        self.quants.push((name.clone(), ty));
                    }
                    let body = self.term(argv[0]);
                    self.bound.truncate(self.bound.len() - tys.len());
                    self.bound_tys.truncate(self.bound_tys.len() - tys.len());
                    self.quants.truncate(self.quants.len() - tys.len());
                    let mut t = body?;
                    let k = if q.forall { "all" } else { "ex" };
                    for (name, ty) in tys.iter().rev() {
                        t = format!(".{k} {name:?} {ty} {}", paren(&t));
                    }
                    return Ok(Val::Term(t));
                }
                // The hash of bytes the source gives is a constant, the real keccak256, as
                // solar-verify computes it (`Vc::keccak_solidity`): a literal anywhere.
                if n == "keccak256"
                    && let Some(h) = Self::known_hash(&argv)
                {
                    return Ok(Val::Term(format!(".lit {h}")));
                }
                if n == "keccak256" && !self.quants.is_empty() && !self.in_fn {
                    // The binders the hashed bytes encode directly: `abi.encode(..)` whose every
                    // argument that reads a binder is that binder itself, each once. Distinct
                    // values of those binders are then distinct inputs, so their domain counts.
                    // Anything else (a masked or computed argument, encodePacked) is not counted.
                    let direct = (|| -> Option<Vec<&Ty>> {
                        let [arg] = &argv[..] else { return None };
                        let ExprKind::Call(enc, eargs) = &arg.peel_parens().kind else {
                            return None;
                        };
                        let ExprKind::Member(b, m) = &enc.kind else { return None };
                        if !matches!(&b.kind, ExprKind::Ident(i) if i.as_str() == "abi")
                            || m.as_str() != "encode"
                        {
                            return None;
                        }
                        let mut read: Vec<&Ty> = vec![];
                        let mut seen: Vec<&str> = vec![];
                        for a in eargs.exprs() {
                            let mut mentions = false;
                            walk::sub_exprs(a, &mut |x| {
                                if let ExprKind::Ident(i) = &x.kind
                                    && self.quants.iter().any(|(b, _)| b == i.as_str())
                                {
                                    mentions = true;
                                }
                            });
                            if !mentions {
                                continue;
                            }
                            let ExprKind::Ident(i) = &a.peel_parens().kind else { return None };
                            let (b, ty) =
                                self.quants.iter().rev().find(|(b, _)| b == i.as_str())?;
                            if seen.contains(&b.as_str()) {
                                return None;
                            }
                            seen.push(b.as_str());
                            read.push(ty);
                        }
                        (!read.is_empty()).then_some(read)
                    })();
                    return Err((sp, keccak_quantified(direct.as_deref())));
                }
                if n == "keccak256" {
                    let t = self.keccak_encode(&argv, sp)?;
                    if !hside {
                        return Err((sp, keccak_side()));
                    }
                    self.hashed = true;
                    return Ok(Val::Term(t));
                }
                let c = self.c;
                let f = c
                    .funcs
                    .iter()
                    .find(|f| f.name == n && f.params.len() == argv.len())
                    .ok_or((sp, format!("call of `{n}` not exported")))?;
                // The function is the one `c` runs (an override, as an internal call dispatches),
                // of a function declared where the spec is written: the one the compiler resolves
                // the call to there, where it has an answer.
                if let Some(g) = self.callee(n, callee, argv.len()) {
                    let g = g?;
                    let names = self.names.ok_or((sp, disagree(n)))?;
                    // `f` runs for `g` when it overrides it: same name and parameter types, and
                    // `g` is no private function (which nothing overrides: a derived contract's
                    // function of that signature is another function).
                    let private = self
                        .p
                        .contracts
                        .iter()
                        .flat_map(|d| d.funcs.iter().chain(&d.overridden))
                        .find(|h| h.span == g)
                        .is_none_or(|h| {
                            h.item.header.visibility() == Some(ast::Visibility::Private)
                        });
                    let overrides = !private
                        && names.sig(f.span).is_some()
                        && names.sig(f.span) == names.sig(g)
                        && names.fn_item(g).is_some_and(|(gn, _)| gn == f.name);
                    if f.span != g && !overrides {
                        return Err((sp, disagree(n)));
                    }
                } else if self.scope.as_deref() != Some(c.name.as_str()) {
                    let here =
                        self.scope.as_deref().and_then(|s| self.p.contract(s)).is_some_and(|d| {
                            d.funcs
                                .iter()
                                .chain(&d.overridden)
                                .any(|g| g.name == n && g.params.len() == argv.len())
                        });
                    if !here {
                        return Err((
                            sp,
                            format!(
                                "spec function `{n}` is not declared where the spec is written, only in `{}`",
                                c.name
                            ),
                        ));
                    }
                }
                // solar-verify resolves a name to a quantifier binder in scope before anything
                // else, also inside a spec function's body it unfolds there; the export reads the
                // function's own declarations. Where a binder in scope shares a name the body (or a
                // spec function it calls) reads, the two disagree: refused.
                if self.ghost_rhs {
                    return Err((sp, format!("a ghost update calls spec function `{n}`")));
                }
                if let Some((b, g)) = self.binder_clash(f) {
                    return Err((
                        sp,
                        format!(
                            "spec function `{g}` reads `{b}`, which a quantifier binder in scope also names (solar-verify would read the binder there)"
                        ),
                    ));
                }
                let mut ts = vec![];
                for a in &argv {
                    ts.push(paren(&self.term(a)?));
                }
                self.spec_fn(f, sp)?;
                // A spec function whose value is a keccak256 term is held to keccak256's rules at
                // each call, however often it was exported before: never under a quantifier (also
                // one its caller binds, around a call in a spec function's body), and only as a
                // whole side of a positive equation.
                if self.fns.iter().any(|g| g.name == f.name && g.hashes) {
                    let why = if !self.quants.is_empty() {
                        keccak_quantified(None)
                    } else if !hside {
                        keccak_side()
                    } else {
                        String::new()
                    };
                    if !why.is_empty() {
                        return Err((
                            sp,
                            format!("spec function `{n}` is a keccak256 term: {why}"),
                        ));
                    }
                    self.hashed = true;
                }
                Val::Term(format!(".call {n:?} [{}]", ts.join(", ")))
            }
            _ => return Err((sp, "expression not exported".into())),
        })
    }

    /// The term of `l op r` for a bit operator, whose 256-bit word `t` the spec language computes
    /// (`BinOp.band` and the rest work on the operands' two's complement words): as solar-verify
    /// reads it in a spec (`Vc::arith`). When an operand is signed (of an `intN` type, or an
    /// untyped value whose term solar-verify writes negated, such as `-1` or `a - b`), it reads
    /// the result's low `n` bits as a signed `n`-bit value, `n` the width that holds both typed
    /// operands (`intN`: `N`; `uintN`: `N + 1`), else 256; otherwise the word itself. An operand
    /// whose sign solar-verify decides by a term the export does not know is refused.
    fn signed_bits(&mut self, l: &'a Expr<'a>, r: &'a Expr<'a>, t: String, sp: Span) -> R<String> {
        let (Some(a), Some(b)) = (self.bit_operand(l)?, self.bit_operand(r)?) else {
            return Err((
                sp,
                "bit operator on an operand whose type the export cannot tell (its sign decides how the result is read)".into(),
            ));
        };
        let neg = |o: &BitOperand| match o {
            BitOperand::Typed(ty) => matches!(ty, Ty::Int(_)),
            BitOperand::Untyped { neg } => *neg,
        };
        if !neg(&a) && !neg(&b) {
            return Ok(t);
        }
        let width = |o: &BitOperand| match o {
            BitOperand::Typed(Ty::Int(n)) => Some(u32::from(*n)),
            BitOperand::Typed(Ty::Uint(n)) => Some(u32::from(*n) + 1),
            _ => None,
        };
        let n = match (width(&a), width(&b)) {
            (Some(x), Some(y)) => x.max(y).min(256),
            _ => 256,
        };
        let lit = |v: num_bigint::BigInt| format!(".lit {v}");
        let low = if n == 256 { t } else { bin("mod", &t, &lit(crate::ty::pow2(n))) };
        let half = lit(crate::ty::pow2(n - 1));
        let full = lit(crate::ty::pow2(n));
        Ok(format!(
            ".ite {} {} {}",
            paren(&bin("ge", &low, &half)),
            paren(&bin("sub", &low, &full)),
            paren(&low)
        ))
    }

    /// The term of the conversion `T(a)` to an integer or address type `T`, as solar-verify
    /// evaluates it in a spec (`Vc::cast`): the value itself where `T` holds every value of
    /// `a`'s type (a widening: `uintN` from `uintM`, M <= N; `intN` from `intM`, M <= N, or from
    /// `uintM`, M < N; an address; or from a type other than an integer, such as an address or an
    /// enum), else the value wrapped into `T`'s range: modulo `2^N`, and for `intN` read as two's
    /// complement. solar-verify wraps with SMT's Euclidean `mod`; the spec language's `.mod` is
    /// `Int.tmod`, so `x mod m` is written `(x tmod m + m) tmod m`, which equals it for `m > 0`.
    /// A conversion from or to `bytesN` or `bool`, or of an operand whose type the export cannot
    /// tell, is refused.
    fn conversion(&mut self, t: &ast::Type<'_>, a: &'a Expr<'a>, sp: Span) -> R<String> {
        let target = match &t.kind {
            TypeKind::Elementary(ElementaryType::UInt(n)) => Ty::Uint(n.bits()),
            TypeKind::Elementary(ElementaryType::Int(n)) => Ty::Int(n.bits()),
            TypeKind::Elementary(ElementaryType::Address(_)) => Ty::Addr,
            _ => return Err((sp, "conversion not exported".into())),
        };
        let Some(source) = self.bit_operand(a)? else {
            return Err((sp, "conversion of an operand whose type the export cannot tell".into()));
        };
        if matches!(source, BitOperand::Typed(Ty::Bytes(_) | Ty::Bool | Ty::Opaque)) {
            return Err((sp, "conversion from that type not exported".into()));
        }
        let x = self.term(a)?;
        let keep = match (&target, &source) {
            (Ty::Addr, _) => true,
            (Ty::Uint(n), BitOperand::Typed(Ty::Uint(m))) => n >= m,
            (Ty::Int(n), BitOperand::Typed(Ty::Int(m))) => n >= m,
            (Ty::Int(n), BitOperand::Typed(Ty::Uint(m))) => n > m,
            (_, BitOperand::Typed(Ty::Uint(_) | Ty::Int(_))) | (_, BitOperand::Untyped { .. }) => {
                false
            }
            // an address, an enum, a contract: kept as solar-verify keeps it
            _ => true,
        };
        if keep {
            return Ok(x);
        }
        let lit = |v: num_bigint::BigInt| format!(".lit {v}");
        let emod = |t: &str, m: &str| bin("mod", &bin("add", &bin("mod", t, m), m), m);
        Ok(match target {
            Ty::Uint(n) => emod(&x, &lit(crate::ty::pow2(u32::from(n)))),
            Ty::Int(n) => {
                let half = lit(crate::ty::pow2(u32::from(n) - 1));
                let m = lit(crate::ty::pow2(u32::from(n)));
                bin("sub", &emod(&bin("add", &x, &half), &m), &half)
            }
            _ => x,
        })
    }

    /// The declared type of a comparison operand, as solar-verify reads it to right-pad the
    /// narrower of two `bytesN` (`Vc::widen_pair`): a ternary's when both branches have one
    /// (`Vc::eval`'s spec ternary keeps it), `old(x)`'s that of `x`, a hash's `uint256`
    /// (`Vc::keccak_solidity`), a length's `uint256`, a state variable's also inside a spec
    /// function's body (a constant there is a literal), else `bit_operand`'s (an untyped literal
    /// or arithmetic is never widened). None when the export cannot tell.
    fn cmp_ty(&mut self, e: &'a Expr<'a>) -> Option<BitOperand> {
        let e = e.peel_parens();
        match &e.kind {
            ExprKind::Ternary(_, a, b) => {
                return match (self.cmp_ty(a), self.cmp_ty(b)) {
                    (Some(BitOperand::Typed(x)), Some(BitOperand::Typed(y))) if x == y => {
                        Some(BitOperand::Typed(x))
                    }
                    (Some(BitOperand::Untyped { .. }), Some(BitOperand::Untyped { .. })) => {
                        Some(BitOperand::Untyped { neg: false })
                    }
                    _ => None,
                };
            }
            ExprKind::Call(c, args) if let ExprKind::Ident(f) = &c.peel_parens().kind => {
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                match (f.as_str(), &argv[..]) {
                    ("keccak256", _) => return Some(BitOperand::Typed(Ty::Uint(256))),
                    ("old", [x]) => return self.cmp_ty(x),
                    _ => {}
                }
            }
            ExprKind::Member(_, m) if m.as_str() == "length" => {
                return Some(BitOperand::Typed(Ty::Uint(256)));
            }
            ExprKind::Ident(i)
                if self.in_fn
                    && !self.bound.iter().any(|b| b == i.as_str())
                    && !self.lets.iter().any(|(m, ..)| m == i.as_str()) =>
            {
                return self
                    .state_var(i.as_str(), e.span)
                    .ok()
                    .flatten()
                    .map(|sv| BitOperand::Typed(sv.ty.clone()));
            }
            _ => {}
        }
        self.bit_operand(e).ok().flatten()
    }

    /// The type of a place or ghost value, which `value` reads.
    fn place_ty(v: &Val) -> Option<Ty> {
        match v {
            Val::Place { ty, .. } | Val::Ghost { ty, .. } => Some(ty.clone()),
            Val::Term(_) => None,
        }
    }

    /// What solar-verify's spec evaluation knows of an operand of a bit operator: its declared
    /// type, or for an untyped value whether its term is written negated (see `signed_bits`).
    /// None when the export cannot tell.
    fn bit_operand(&mut self, e: &'a Expr<'a>) -> R<Option<BitOperand>> {
        use BinOpKind::*;
        let e = e.peel_parens();
        Ok(Some(match &e.kind {
            ExprKind::Tuple(xs) if let [SpannedOption::Some(x)] = &xs[..] => {
                return self.bit_operand(x);
            }
            ExprKind::Lit(l, _) => match &l.kind {
                LitKind::Number(_) => BitOperand::Untyped { neg: false },
                LitKind::Bool(_) => BitOperand::Typed(Ty::Bool),
                _ => return Ok(None),
            },
            ExprKind::Unary(op, x) => match op.kind {
                UnOpKind::Not => BitOperand::Typed(Ty::Bool),
                // `(- x)`, of `x`'s type
                UnOpKind::Neg => match self.bit_operand(x)? {
                    Some(BitOperand::Typed(ty)) => BitOperand::Typed(ty),
                    Some(BitOperand::Untyped { .. }) => BitOperand::Untyped { neg: true },
                    None => return Ok(None),
                },
                _ => return Ok(None),
            },
            ExprKind::Binary(_, op, _) => match op.kind {
                Eq | Ne | Lt | Le | Gt | Ge | And | Or => BitOperand::Typed(Ty::Bool),
                // `(- x y)`, and `(- x (* y q))` for `%`
                Sub | Rem => BitOperand::Untyped { neg: true },
                // `(* x 2^k)`, `(mod ..)` and `(div ..)` for the shifts
                Add | Mul | Div | BitAnd | BitOr | BitXor | Shl | Shr => {
                    BitOperand::Untyped { neg: false }
                }
                _ => return Ok(None),
            },
            ExprKind::Ident(i) if i.as_str() == "this" && !self.shadowed("this", e.span)? => {
                BitOperand::Typed(Ty::Addr)
            }
            ExprKind::Ident(i) => {
                let n = i.as_str();
                if let Some(k) = self.bound.iter().rposition(|b| b == n) {
                    return Ok(self.bound_tys.get(k).cloned().map(BitOperand::Typed));
                }
                if self.in_fn {
                    if let Some((.., ty)) = self.lets.iter().rev().find(|(m, ..)| m == n) {
                        return Ok(Some(BitOperand::Typed(ty.clone())));
                    }
                    return Ok(None);
                }
                if let Some(f) = self.f {
                    match self.local_of(f, n, e.span)? {
                        Some(Local::Arg(i)) => {
                            return Ok(Some(BitOperand::Typed(f.params[i].1.clone())));
                        }
                        Some(Local::Ret(i)) => {
                            return Ok(Some(BitOperand::Typed(f.rets[i].1.clone())));
                        }
                        None => {}
                    }
                    if n == "result" && f.rets.len() == 1 {
                        return Ok(Some(BitOperand::Typed(f.rets[0].1.clone())));
                    }
                }
                match self.state_var(n, e.span)? {
                    Some(sv) => BitOperand::Typed(sv.ty.clone()),
                    None => return Ok(None),
                }
            }
            ExprKind::Call(callee, args) => {
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                match &callee.kind {
                    // A conversion has its target type (`Vc::cast`).
                    ExprKind::Type(t) => match &t.kind {
                        TypeKind::Elementary(ElementaryType::UInt(n)) => {
                            BitOperand::Typed(Ty::Uint(n.bits()))
                        }
                        TypeKind::Elementary(ElementaryType::Int(n)) => {
                            BitOperand::Typed(Ty::Int(n.bits()))
                        }
                        TypeKind::Elementary(ElementaryType::Address(_)) => {
                            BitOperand::Typed(Ty::Addr)
                        }
                        _ => return Ok(None),
                    },
                    ExprKind::Ident(f) if f.as_str() == "old" && argv.len() == 1 => {
                        return self.bit_operand(argv[0]);
                    }
                    // A spec function's value has its return type.
                    ExprKind::Ident(f) => {
                        let g = self
                            .c
                            .funcs
                            .iter()
                            .find(|g| g.name == f.as_str() && g.params.len() == argv.len());
                        match g.and_then(|g| g.rets.first()) {
                            Some((_, ty)) if !f.as_str().starts_with("__") => {
                                BitOperand::Typed(ty.clone())
                            }
                            _ => return Ok(None),
                        }
                    }
                    _ => return Ok(None),
                }
            }
            // The globals the export reads, of the types solar-verify gives them.
            ExprKind::Member(b, m)
                if let ExprKind::Ident(b) = &b.peel_parens().kind
                    && !self.shadowed(b.as_str(), e.span)?
                    && matches!(
                        (b.as_str(), m.as_str()),
                        ("msg", "sender") | ("msg", "value") | ("block", "timestamp")
                    ) =>
            {
                BitOperand::Typed(if m.as_str() == "sender" { Ty::Addr } else { Ty::Uint(256) })
            }
            ExprKind::Index(..) | ExprKind::Member(..) => match self.expr(e)? {
                Val::Place { ty, .. } | Val::Ghost { ty, .. } => BitOperand::Typed(ty),
                Val::Term(_) => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    /// `keccak256(abi.encode(a1, .., an))` of value-typed arguments, as the spec language's
    /// `.keccak [t1, .., tn]`: Keccak-256 of the concatenated 32-byte words `toWord ti`, which is
    /// the ABI encoding of each argument (an integer's two's complement word, an address, a bool's
    /// 0 or 1, a `bytes32`'s word; a number literal as its mobile type's word). Other encodings
    /// (packed, dynamic or reference arguments, `bytesN` below 32, computed untyped values) are
    /// refused.
    fn keccak_encode(&mut self, argv: &[&'a Expr<'a>], sp: Span) -> R<String> {
        let refuse = |why: &str| Err((sp, format!("keccak256 of {why}: not exported")));
        let [arg] = argv else { return refuse("other than one argument") };
        let ExprKind::Call(enc, eargs) = &arg.peel_parens().kind else {
            return refuse("other than abi.encode(..)");
        };
        let ExprKind::Member(b, m) = &enc.kind else { return refuse("other than abi.encode(..)") };
        if !matches!(&b.kind, ExprKind::Ident(i) if i.as_str() == "abi") {
            return refuse("other than abi.encode(..)");
        }
        if m.as_str() != "encode" {
            return refuse(&format!("abi.{} (only abi.encode's words are)", m.as_str()));
        }
        let mut ts = vec![];
        for a in eargs.exprs() {
            let literal = |e: &Expr<'_>| match &e.peel_parens().kind {
                ExprKind::Lit(l, _) => matches!(l.kind, LitKind::Number(_)),
                ExprKind::Unary(op, x) if op.kind == UnOpKind::Neg => {
                    matches!(&x.peel_parens().kind, ExprKind::Lit(l, _) if matches!(l.kind, LitKind::Number(_)))
                }
                _ => false,
            };
            let ok = match self.bit_operand(a)? {
                Some(BitOperand::Typed(ty)) => matches!(
                    ty,
                    Ty::Uint(_)
                        | Ty::Int(_)
                        | Ty::Addr
                        | Ty::Bool
                        | Ty::Contract(_)
                        | Ty::Enum(..)
                        | Ty::Bytes(256)
                ),
                Some(BitOperand::Untyped { .. }) => literal(a),
                None => false,
            };
            if !ok {
                return refuse(
                    "an argument that is no one ABI word (a dynamic, reference or short bytesN value, or a computed one)",
                );
            }
            ts.push(paren(&self.term(a)?));
        }
        Ok(format!(".keccak [{}]", ts.join(", ")))
    }

    /// A name a quantifier binder in scope shares with one that the body of spec function `f`, or
    /// of a spec function it calls, reads, with the function that reads it.
    fn binder_clash(&self, f: &'p Func<'a>) -> Option<(String, String)> {
        if self.quants.is_empty() {
            return None;
        }
        let mut todo = vec![f];
        let mut seen: Vec<&str> = vec![];
        while let Some(g) = todo.pop() {
            if seen.contains(&g.name.as_str()) {
                continue;
            }
            seen.push(&g.name);
            let mut names: Vec<(String, usize)> = vec![];
            let mut exprs: Vec<&'a Expr<'a>> = vec![];
            for st in g.item.body.iter().flat_map(|b| b.stmts.iter()) {
                walk::all_stmts(st, &mut |x| {
                    if let StmtKind::DeclSingle(v) = &x.kind
                        && let Some(n) = v.name
                    {
                        names.push((n.as_str().to_string(), 0));
                    }
                    walk::stmt_exprs(x, &mut |e| exprs.push(e));
                });
            }
            for e in exprs {
                walk::sub_exprs(e, &mut |x| match &x.kind {
                    ExprKind::Ident(i) => names.push((i.as_str().to_string(), 0)),
                    ExprKind::Call(c, args) => {
                        if let ExprKind::Ident(i) = &c.peel_parens().kind {
                            names.push((i.as_str().to_string(), args.len() + 1));
                        }
                    }
                    _ => {}
                });
            }
            for (n, _) in &g.params {
                names.push((n.clone(), 0));
            }
            for (n, k) in &names {
                if *k == 0 && self.quants.iter().any(|(b, _)| b == n) {
                    return Some((n.clone(), g.name.clone()));
                }
                if *k > 0
                    && let Some(h) =
                        self.c.funcs.iter().find(|h| h.name == *n && h.params.len() == k - 1)
                {
                    todo.push(h);
                }
            }
        }
        None
    }

    /// The function (its item's span) the compiler resolves the call of `n` with `arity`
    /// arguments, whose callee is `callee`, to: in a spec function's body (code) the type
    /// checker's callee, in a spec the one function of that name and arity visible where the spec
    /// is written. None where the compiler has no answer; an error when it resolves `n` to no
    /// one such function.
    fn callee(&self, n: &str, callee: &Expr<'_>, arity: usize) -> Option<R<Span>> {
        let names = self.names?;
        if self.in_fn {
            return names.callee(callee.span).map(|c| Ok(c.item));
        }
        Some(match self.means(n, callee.span)? {
            Meaning::Fns(items) => {
                let fit: Vec<Span> = items
                    .into_iter()
                    .filter(|&g| names.fn_item(g).is_some_and(|(_, k)| k == arity))
                    .collect();
                match fit[..] {
                    [g] => Ok(g),
                    _ => Err((callee.span, disagree(n))),
                }
            }
            _ => Err((callee.span, disagree(n))),
        })
    }

    /// Exports a spec function the specs call, once.
    fn spec_fn(&mut self, f: &'p Func<'a>, sp: Span) -> R<()> {
        if self.fns.iter().any(|g| g.name == f.name) {
            return Ok(());
        }
        if self.visiting.contains(&f.name) {
            return Err((sp, format!("spec function `{}` is recursive", f.name)));
        }
        if self.c.funcs.iter().filter(|g| g.name == f.name).count() > 1 {
            return Err((sp, format!("overloaded spec function `{}`", f.name)));
        }
        let [(_, ret)] = &f.rets[..] else {
            return Err((sp, format!("`{}` needs one return value", f.name)));
        };
        let mut params = vec![];
        for (n, t) in &f.params {
            params.push((n.clone(), lean_ty(t, sp)?));
        }
        let ret = lean_ty(ret, sp)?;
        self.visiting.push(f.name.clone());
        let saved = (std::mem::take(&mut self.bound), self.in_fn, self.allow_result);
        let saved_tys = std::mem::take(&mut self.bound_tys);
        // The callee's body sees its own parameters only: a caller's straight-line locals
        // (`lets`) are out of scope there, whichever body path exports it, and come back when
        // it returns.
        let lets = std::mem::take(&mut self.lets);
        // The body is written where the spec function is declared.
        let scope = std::mem::replace(&mut self.scope, self.p.scope_at(f.item.header.span));
        let at = std::mem::replace(&mut self.at, f.item.header.span);
        self.bound = f.params.iter().map(|p| p.0.clone()).collect();
        self.bound_tys = f.params.iter().map(|p| p.1.clone()).collect();
        self.in_fn = true;
        self.allow_result = false;
        let hashed = std::mem::take(&mut self.hashed);
        let b = match f.spec_body {
            Some(body) => {
                // The function's value may be a keccak256 term; each call decides where it is.
                self.hash_side = true;
                self.term(body)
            }
            None => self.straight_line(f, sp),
        };
        let hashes = std::mem::replace(&mut self.hashed, hashed);
        (self.bound, self.in_fn, self.allow_result) = saved;
        self.bound_tys = saved_tys;
        self.lets = lets;
        self.scope = scope;
        self.at = at;
        self.visiting.pop();
        let body = b?;
        self.fns.push(SpecFnOut {
            name: f.name.clone(),
            params,
            ret,
            body,
            opaque: f.opaque,
            hashes,
        });
        Ok(())
    }
}

impl<'p, 'a> Cx<'p, 'a> {
    /// The value of spec function `f` whose body is straight-line code: declarations of
    /// value-typed locals with their initial values, assignments (plain or compound arithmetic)
    /// to those locals or to parameters, then `return e`. Spec terms are total and pure, so each
    /// variable stands for the term of its latest assignment, and the function's value is `e`
    /// with them substituted, exactly as the body computes it in the spec language's integers.
    /// Anything else (branches, loops, blocks, `unchecked`, other statements) is refused.
    fn straight_line(&mut self, f: &'p Func<'a>, sp: Span) -> R<String> {
        let no = || (sp, format!("`{}` has no single-return body", f.name));
        use ast::StateMutability::*;
        if !matches!(f.item.header.state_mutability(), Pure | View) {
            return Err(no());
        }
        let Some(body) = &f.item.body else { return Err(no()) };
        let Some((last, init)) = body.stmts.split_last() else { return Err(no()) };
        let StmtKind::Return(Some(ret)) = &last.kind else { return Err(no()) };
        let saved = std::mem::take(&mut self.lets);
        let r = self.straight_stmts(f, init, ret);
        self.lets = saved;
        r
    }

    fn straight_stmts(
        &mut self,
        f: &'p Func<'a>,
        stmts: &'a [ast::Stmt<'a>],
        ret: &'a Expr<'a>,
    ) -> R<String> {
        let refuse = |at: Span, why: &str| {
            (at, format!("body of spec function `{}` not exported: {why}", f.name))
        };
        let params = &f.item.header.parameters.vars;
        for st in stmts {
            match &st.kind {
                StmtKind::DeclSingle(v) => {
                    let (Some(n), Some(init)) = (v.name, v.initializer.as_deref()) else {
                        return Err(refuse(st.span, "a local without an initial value"));
                    };
                    let ty = match &v.ty.kind {
                        TypeKind::Elementary(ElementaryType::UInt(b)) => Some(Ty::Uint(b.bits())),
                        TypeKind::Elementary(ElementaryType::Int(b)) => Some(Ty::Int(b.bits())),
                        TypeKind::Elementary(ElementaryType::Bool) => Some(Ty::Bool),
                        TypeKind::Elementary(ElementaryType::Address(_)) => Some(Ty::Addr),
                        _ => None,
                    };
                    let (Some(ty), None) = (ty, v.data_location) else {
                        return Err(refuse(st.span, "a local not of a value type"));
                    };
                    let t = self.term(init)?;
                    self.lets.push((n.as_str().to_string(), n.span, t, ty));
                }
                StmtKind::Expr(e) => {
                    let ExprKind::Assign(lhs, op, rhs) = &e.kind else {
                        return Err(refuse(
                            st.span,
                            "a statement other than a declaration or an assignment",
                        ));
                    };
                    let ExprKind::Ident(x) = &lhs.peel_parens().kind else {
                        return Err(refuse(
                            st.span,
                            "an assignment to other than a local or parameter",
                        ));
                    };
                    let n = x.as_str();
                    // The variable assigned: a local of the body, else a parameter.
                    let (decl, ty) = match self.lets.iter().rev().find(|(m, ..)| m == n) {
                        Some((_, d, _, ty)) => (*d, ty.clone()),
                        None => params
                            .iter()
                            .zip(&f.params)
                            .find_map(|(p, (_, ty))| {
                                p.name.filter(|i| i.as_str() == n).map(|i| (i.span, ty.clone()))
                            })
                            .ok_or(refuse(
                                lhs.span,
                                "an assignment to other than a local or parameter",
                            ))?,
                    };
                    if let Some(names) = self.names
                        && names.decl_of(x.span).is_some_and(|u| u != decl)
                    {
                        return Err((x.span, disagree(n)));
                    }
                    let rv = self.term(rhs)?;
                    let t = match op {
                        None => rv,
                        Some(op) => {
                            use BinOpKind::*;
                            let name = match op.kind {
                                Add => "add",
                                Sub => "sub",
                                Mul => "mul",
                                Div => "div",
                                Rem => "mod",
                                _ => {
                                    return Err(refuse(
                                        st.span,
                                        "a compound assignment of that operator",
                                    ));
                                }
                            };
                            let cur = self.ident(n, x.span)?;
                            let cur = self.value(cur, x.span)?;
                            bin(name, &cur, &rv)
                        }
                    };
                    self.lets.push((n.to_string(), decl, t, ty));
                }
                _ => {
                    return Err(refuse(
                        st.span,
                        "a statement other than a declaration or an assignment",
                    ));
                }
            }
        }
        // The function's value may be a keccak256 term; each call decides where it is.
        self.hash_side = true;
        self.term(ret)
    }
}

impl<'p, 'a> Cx<'p, 'a> {
    /// The ghost updates of `f` (an entry point or a constructor), each `(g, keys, e)` as Lean
    /// text, in program order; or why `f`'s ghost transition is not exported. Exported only when
    /// it is complete: every ghost update a successful call of `f` runs is a ghost tag on a
    /// statement at the top of `f`'s body, before any `return`; `f`'s modifiers each run the body
    /// exactly once; and nothing `f` runs (its body, its modifiers and their arguments, the
    /// functions they call, transitively, and for a constructor its base constructors and state
    /// initializers) updates a ghost elsewhere, makes an external call (which may re-enter code
    /// that does), self-destructs, runs inline assembly or calls through a pointer (see
    /// `GhostReach`). Each right side reads only the arguments (of parameters neither the body nor
    /// a modifier argument assigns: solar-verify reads their current values), the environment,
    /// literals and ghosts, as solar-verify evaluates it: unbounded, in spec mode.
    fn ghost_sets(&mut self, f: &'p Func<'a>, reach: &GhostReach) -> R<Vec<String>> {
        let sp = f.item.header.span;
        let Some(body) = &f.item.body else { return Ok(vec![]) };
        let ghost_of = |e: &'a Expr<'a>| -> bool {
            matches!(&e.kind, ExprKind::Assign(l, ..) if walk::root_idents(l).iter().any(|r| {
                self.c.state.iter().any(|s| s.ghost_decl.is_some() && s.name == r.as_str())
            }))
        };
        let updates_at = |st: &'a Stmt<'a>| -> Vec<&'p Spec<'a>> {
            self.p
                .stmt_specs
                .get(&st.span)
                .map(|v| {
                    v.iter()
                        .filter(|(t, s)| t == "ghost" && ghost_of(s.expr))
                        .map(|(_, s)| s)
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut top = vec![];
        let mut last = None;
        let mut nested = false;
        for st in body.stmts.iter() {
            let here = updates_at(st);
            if !here.is_empty() {
                last = Some(st.span);
            }
            top.extend(here);
            walk::sub_stmts(st, &mut |c| {
                walk::all_stmts(c, &mut |x| nested |= !updates_at(x).is_empty());
            });
        }
        if nested {
            return Err((
                sp,
                format!("a ghost update of `{}` is inside a block, branch or loop", f.name),
            ));
        }
        let fname = &f.name;
        if !reach.any_writer {
            return Ok(vec![]);
        }
        // What runs with the body: its own code, its modifiers' and their arguments.
        let own = reach.scan(self.p, self.c, body.stmts.iter().collect());
        if let Some(why) = own.other {
            return Err((sp, format!("`{fname}` {why}")));
        }
        let mut callees = own.callees;
        for m in f.item.header.modifiers.iter() {
            let mn = m.name.last().as_str();
            for a in m.arguments.exprs() {
                let r = reach.scan_expr(self.p, self.c, a);
                if let Some(why) = r.other {
                    return Err((sp, format!("a modifier argument of `{fname}` {why}")));
                }
                callees.extend(r.callees);
            }
            if self.p.contract(mn).is_some() && !self.c.modifiers.contains_key(mn) {
                // a base constructor's arguments: its body is the base constructor's (below)
                continue;
            }
            let Some(md) = self.c.modifiers.get(mn) else {
                return Err((sp, format!("modifier `{mn}` of `{fname}` is not found")));
            };
            if let Some(why) = reach.why(mn) {
                return Err((sp, format!("modifier `{mn}` {why}")));
            }
            let Some(mb) = &md.body else { continue };
            if !top.is_empty() {
                let mut placeholders = 0;
                let mut bad = false;
                for st in mb.stmts.iter() {
                    walk::all_stmts(st, &mut |x| match x.kind {
                        StmtKind::Placeholder => placeholders += 1,
                        StmtKind::Return(_) | StmtKind::Assembly(..) => bad = true,
                        _ => {}
                    });
                }
                let at_top = mb.stmts.iter().any(|st| matches!(st.kind, StmtKind::Placeholder));
                if bad || placeholders != 1 || !at_top {
                    return Err((
                        sp,
                        format!("modifier `{mn}` may run the body of `{fname}` other than once"),
                    ));
                }
            }
        }
        // A constructor also runs its bases' constructors and the state initializers.
        if f.item.kind.is_constructor() {
            for (b, item) in &self.c.base_ctors {
                let mut stmts: Vec<&'a Stmt<'a>> =
                    item.body.iter().flat_map(|b| b.stmts.iter()).collect();
                let mut exprs: Vec<&'a Expr<'a>> = vec![];
                for m in item.header.modifiers.iter() {
                    exprs.extend(m.arguments.exprs());
                    if let Some(md) = self.c.modifiers.get(m.name.last().as_str()) {
                        stmts.extend(md.body.iter().flat_map(|b| b.stmts.iter()));
                    }
                }
                let mut r = reach.scan(self.p, self.c, stmts);
                for e in exprs {
                    let x = reach.scan_expr(self.p, self.c, e);
                    r.other = r.other.or(x.other);
                    r.callees.extend(x.callees);
                }
                if r.writes {
                    return Err((
                        sp,
                        format!("the constructor of base `{b}` updates a ghost variable"),
                    ));
                }
                if let Some(why) = r.other {
                    return Err((sp, format!("the constructor of base `{b}` {why}")));
                }
                callees.extend(r.callees);
            }
            // The arguments the hierarchy gives base constructors (`is B(..)`), evaluated before
            // any constructor body runs.
            for (b, args) in &self.c.base_args {
                for e in args.exprs() {
                    let r = reach.scan_expr(self.p, self.c, e);
                    if let Some(why) = r.other {
                        return Err((sp, format!("an argument to base `{b}`'s constructor {why}")));
                    }
                    callees.extend(r.callees);
                }
            }
            for v in self.c.state.iter().filter_map(|v| v.init) {
                let r = reach.scan_expr(self.p, self.c, v);
                if let Some(why) = r.other {
                    return Err((sp, format!("a state variable's initializer {why}")));
                }
                callees.extend(r.callees);
            }
        }
        for g in &callees {
            if let Some(why) = reach.why(g) {
                return Err((sp, format!("`{fname}` calls `{g}`, which {why}")));
            }
        }
        let mut early_return = false;
        for st in body.stmts.iter() {
            walk::all_stmts(st, &mut |x| {
                if matches!(x.kind, StmtKind::Return(_))
                    && last.is_some_and(|l| x.span.lo() < l.lo())
                {
                    early_return = true;
                }
            });
        }
        if top.is_empty() {
            return Ok(vec![]);
        }
        if top.is_empty() {
            return Ok(vec![]);
        }
        if early_return {
            return Err((sp, format!("`{fname}` may return before a ghost update")));
        }
        let saved = (self.f, self.allow_old, self.allow_result, self.ghost_rhs);
        self.f = Some(f);
        self.allow_old = false;
        self.allow_result = false;
        self.ghost_rhs = true;
        let r = top.iter().map(|u| self.ghost_set(f, u)).collect::<R<Vec<_>>>();
        (self.f, self.allow_old, self.allow_result, self.ghost_rhs) = saved;
        r
    }

    /// One ghost update `g[k..] = e` (or `op=`) of `f`, as `(g, [k..], e)`.
    fn ghost_set(&mut self, f: &'p Func<'a>, u: &'p Spec<'a>) -> R<String> {
        let ExprKind::Assign(l, op, r) = &u.expr.kind else {
            return Err((u.span, "ghost update is not an assignment".into()));
        };
        self.scope = self.p.scope_at(u.span);
        self.at = u.span;
        // A local is no argument, and a parameter the body assigns has its current value there.
        let mut locals: Vec<String> = vec![];
        for st in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(st, &mut |x| match &x.kind {
                StmtKind::DeclSingle(v) => locals.extend(v.name.map(|n| n.as_str().to_string())),
                StmtKind::DeclMulti(vs, _) => locals.extend(
                    vs.iter()
                        .filter_map(|v| match v {
                            SpannedOption::Some(v) => v.name,
                            SpannedOption::None(_) => None,
                        })
                        .map(|n| n.as_str().to_string()),
                ),
                _ => {}
            });
        }
        for e in [&**l, &**r] {
            let mut hit = None;
            walk::sub_exprs(e, &mut |x| {
                if let ExprKind::Ident(i) = &x.kind {
                    let n = i.as_str();
                    if locals.iter().any(|m| m == n) {
                        hit.get_or_insert_with(|| format!("a ghost update reads local `{n}`"));
                    } else if f.params.iter().any(|(p, _)| p == n)
                        && (assigns(f, n, self.names) || modifier_args_assign(f, n))
                    {
                        hit.get_or_insert_with(|| {
                            format!("a ghost update reads parameter `{n}`, which the body or a modifier argument assigns")
                        });
                    }
                }
            });
            if let Some(why) = hit {
                return Err((u.span, why));
            }
        }
        let mut keys = vec![];
        let mut target = l.peel_parens();
        while let ExprKind::Index(base, IndexKind::Index(Some(k))) = &target.kind {
            keys.push(self.term(k)?);
            target = base.peel_parens();
        }
        keys.reverse();
        let ExprKind::Ident(g) = &target.kind else {
            return Err((u.span, "ghost update of a struct field or slice".into()));
        };
        let g = g.as_str();
        let rv = self.term(r)?;
        let ks: Vec<String> = keys.iter().map(|k| paren(k)).collect();
        let cur = format!(".ghost {g:?} [{}]", ks.join(", "));
        let t = match op {
            None => rv,
            Some(op) => {
                use BinOpKind::*;
                let name = match op.kind {
                    Add => "add",
                    Sub => "sub",
                    Mul => "mul",
                    Div => "div",
                    Rem => "mod",
                    _ => return Err((u.span, "ghost update with that compound operator".into())),
                };
                bin(name, &cur, &rv)
            }
        };
        Ok(format!("({g:?}, [{}], {})", ks.join(", "), paren(&t)))
    }
}

/// The constructor `f`'s spec as Lean text `([params], [requires], [ensures], [succeedsIf])`: as a
/// function's, over its arguments, the deployment's environment and the storage it leaves. `old`
/// would read the state before the constructor runs, which no observable shows: refused.
fn ctor_spec<'p, 'a>(cx: &mut Cx<'p, 'a>, program: &'p Program<'a>, f: &'p Func<'a>) -> R<String> {
    let sp = f.item.header.span;
    for s in f.requires.iter().chain(&f.ensures).chain(&f.succeeds) {
        let mut old = false;
        walk::sub_exprs(s.expr, &mut |x| {
            if let ExprKind::Call(c, _) = &x.kind
                && matches!(&c.kind, ExprKind::Ident(i) if i.as_str() == "old")
            {
                old = true;
            }
        });
        if old {
            return Err((
                s.span,
                "`old` in a constructor's spec reads the state before deployment".into(),
            ));
        }
    }
    let mut params = vec![];
    for (v, (pn, ty)) in f.item.header.parameters.vars.iter().zip(&f.params) {
        if matches!(v.ty.kind, TypeKind::Elementary(ElementaryType::Bytes | ElementaryType::String))
        {
            if f.requires.iter().chain(&f.ensures).chain(&f.succeeds).any(|s| mentions(s, pn)) {
                return Err((
                    v.span,
                    format!("a spec reads dynamic parameter `{pn}`: not exported"),
                ));
            }
            params.push("(.uint 256)".to_string());
            continue;
        }
        let reference = v.data_location == Some(ast::DataLocation::Memory)
            && matches!(ty, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque);
        if reference
            && assigns(f, pn, program.names.as_ref())
            && f.ensures.iter().any(|s| mentions(s, pn))
        {
            return Err((
                sp,
                format!("an ensures reads reference parameter `{pn}`, which the body writes"),
            ));
        }
        params.push(abi_ty(program, v, v.span)?);
    }
    cx.f = Some(f);
    let r = (|| {
        let requires = specs_of(cx, &f.requires, false)?;
        // An ensures holds once the constructor returns; it has no return values.
        let ensures = specs_of(cx, &f.ensures, true)?;
        let succeeds = specs_of(cx, &f.succeeds, false)?;
        Ok((requires, ensures, succeeds))
    })();
    cx.f = None;
    let (requires, ensures, succeeds) = r?;
    Ok(format!(
        "([{}], {}, {}, {})",
        params.join(", "),
        list(&requires),
        list(&ensures),
        list(&succeeds)
    ))
}

/// What a piece of code does that bears on a ghost transition (see `GhostReach::scan`).
#[derive(Default)]
struct GhostScan {
    /// It updates a ghost of the contract.
    writes: bool,
    /// Something else that keeps the transition from being stated, as "makes an external call".
    other: Option<String>,
    /// The functions and modifiers it calls, by name.
    callees: Vec<String>,
}

/// For every function, modifier and library function a contract's calls may reach, by name (one
/// entry for all of a name's declarations, which over-approximates): why running it keeps a ghost
/// transition from being stated, if it does. That is when it updates a ghost variable, makes an
/// external call or creates a contract (code it runs may re-enter code that does), self-destructs
/// (a successful halt), runs inline assembly, calls through a pointer, or calls, transitively,
/// a function or modifier that does any of these.
struct GhostReach {
    why: FxHashMap<String, String>,
    /// Some function or modifier updates a ghost variable: without one, every transition leaves
    /// the ghost state as it was.
    any_writer: bool,
}

impl GhostReach {
    fn new<'a>(p: &Program<'a>, c: &Contract<'a>) -> Self {
        let mut nodes: FxHashMap<String, GhostScan> = FxHashMap::default();
        let mut add = |name: &str, s: GhostScan| {
            let e = nodes.entry(name.to_string()).or_default();
            e.writes |= s.writes;
            if e.other.is_none() {
                e.other = s.other;
            }
            e.callees.extend(s.callees);
        };
        let lib = p.contracts.iter().filter(|l| l.kind == ast::ContractKind::Library);
        for f in c.funcs.iter().chain(&c.overridden).chain(lib.flat_map(|l| l.funcs.iter())) {
            let mut s =
                Self::scan_with(p, c, f.item.body.iter().flat_map(|b| b.stmts.iter()).collect());
            for m in f.item.header.modifiers.iter() {
                s.callees.push(m.name.last().as_str().to_string());
                for a in m.arguments.exprs() {
                    let x = Self::scan_expr_with(p, c, a);
                    s.other = s.other.or(x.other);
                    s.callees.extend(x.callees);
                }
            }
            add(&f.name, s);
        }
        for (n, m) in &c.modifiers {
            add(n, Self::scan_with(p, c, m.body.iter().flat_map(|b| b.stmts.iter()).collect()));
        }
        // Base constructors run only in the deployment, but a ghost one of them updates makes the
        // constructor's transition one to state: no name calls them.
        for (b, item) in &c.base_ctors {
            let s = Self::scan_with(p, c, item.body.iter().flat_map(|b| b.stmts.iter()).collect());
            add(&format!("{b}.constructor"), s);
        }
        let any_writer = nodes.values().any(|s| s.writes);
        let mut why: FxHashMap<String, String> = FxHashMap::default();
        for (n, s) in &nodes {
            if s.writes {
                why.insert(n.clone(), "updates a ghost variable".into());
            } else if let Some(o) = &s.other {
                why.insert(n.clone(), o.clone());
            }
        }
        loop {
            let mut grew = false;
            for (n, s) in &nodes {
                if why.contains_key(n) {
                    continue;
                }
                if let Some(g) = s.callees.iter().find(|g| why.contains_key(*g)) {
                    let w = format!("calls `{g}`, which {}", why[g]);
                    why.insert(n.clone(), w);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        Self { why, any_writer }
    }

    fn why(&self, name: &str) -> Option<&String> {
        self.why.get(name)
    }

    fn scan<'a>(&self, p: &Program<'a>, c: &Contract<'a>, stmts: Vec<&'a Stmt<'a>>) -> GhostScan {
        Self::scan_with(p, c, stmts)
    }

    fn scan_expr<'a>(&self, p: &Program<'a>, c: &Contract<'a>, e: &'a Expr<'a>) -> GhostScan {
        Self::scan_expr_with(p, c, e)
    }

    /// What `stmts` (and every statement in them) do, not counting what their callees do.
    fn scan_with<'a>(p: &Program<'a>, c: &Contract<'a>, stmts: Vec<&'a Stmt<'a>>) -> GhostScan {
        let is_ghost = |n: &str| c.state.iter().any(|s| s.ghost_decl.is_some() && s.name == n);
        let mut out = GhostScan::default();
        let mut exprs = vec![];
        for st in stmts {
            walk::all_stmts(st, &mut |x| {
                if let Some(v) = p.stmt_specs.get(&x.span) {
                    for (t, s) in v {
                        if let ExprKind::Assign(l, ..) = &s.expr.kind
                            && t == "ghost"
                            && walk::root_idents(l).iter().any(|r| is_ghost(r.as_str()))
                        {
                            out.writes = true;
                        }
                    }
                }
                if matches!(x.kind, StmtKind::Assembly(..)) && out.other.is_none() {
                    out.other = Some("runs inline assembly (which may call out or halt)".into());
                }
                walk::stmt_exprs(x, &mut |e| exprs.push(e));
            });
        }
        for e in exprs {
            let x = Self::scan_expr_with(p, c, e);
            out.other = out.other.or(x.other);
            out.callees.extend(x.callees);
        }
        out
    }

    /// What evaluating `e` does, not counting what its callees do.
    fn scan_expr_with<'a>(p: &Program<'a>, c: &Contract<'a>, e: &'a Expr<'a>) -> GhostScan {
        let mut out = GhostScan::default();
        walk::sub_exprs(e, &mut |x| {
            let why = match &x.kind {
                ExprKind::New(_) => Some("creates a contract (whose code may re-enter)".to_string()),
                ExprKind::Call(callee, _) => match call_kind(p, c, callee) {
                    CallKind::Internal(n) => {
                        out.callees.push(n);
                        None
                    }
                    CallKind::Builtin => None,
                    CallKind::External => {
                        Some("makes an external call (which may re-enter code that updates ghost variables)".into())
                    }
                    CallKind::SelfDestruct => {
                        Some("may self-destruct (a successful halt that skips later ghost updates)".into())
                    }
                    CallKind::Unknown => Some("calls through a function pointer or a computed callee".into()),
                },
                _ => None,
            };
            if out.other.is_none() {
                out.other = why;
            }
        });
        out
    }
}

/// What a call's callee runs, as far as a ghost transition is concerned.
enum CallKind {
    /// A function or modifier of the program, by name.
    Internal(String),
    /// A builtin, a conversion or a constructor of a value: no code of the program.
    Builtin,
    External,
    SelfDestruct,
    Unknown,
}

fn call_kind(p: &Program<'_>, c: &Contract<'_>, callee: &Expr<'_>) -> CallKind {
    let mut callee = callee.peel_parens();
    if let ExprKind::CallOptions(inner, _) = &callee.kind {
        callee = inner.peel_parens();
    }
    let is_fn = |n: &str| {
        c.funcs.iter().chain(&c.overridden).any(|f| f.name == n)
            || p.contracts.iter().any(|l| {
                l.kind == ast::ContractKind::Library && l.funcs.iter().any(|f| f.name == n)
            })
    };
    let is_type = |n: &str| {
        p.contract(n).is_some()
            || p.struct_fields(n).is_some()
            || p.enums.contains_key(n)
            || p.udvts.contains_key(n)
            || p.enum_decls.iter().any(|d| d.name == n)
            || p.structs.iter().any(|(k, _)| k == n || k.rsplit('.').next() == Some(n))
    };
    match &callee.kind {
        ExprKind::Type(_) | ExprKind::TypeCall(_) => CallKind::Builtin,
        ExprKind::New(_) => CallKind::External,
        ExprKind::Ident(i) => match i.as_str() {
            "selfdestruct" | "suicide" => CallKind::SelfDestruct,
            "require" | "assert" | "revert" | "keccak256" | "sha256" | "ripemd160"
            | "ecrecover" | "addmod" | "mulmod" | "blockhash" | "blobhash" | "gasleft"
            | "payable" | "type" => CallKind::Builtin,
            n if is_fn(n) => CallKind::Internal(n.to_string()),
            n if is_type(n) => CallKind::Builtin,
            _ => CallKind::Unknown,
        },
        ExprKind::Member(base, m) => {
            let m = m.as_str();
            if let ExprKind::Ident(b) = &base.peel_parens().kind {
                let b = b.as_str();
                if b == "super" {
                    return CallKind::Internal(m.to_string());
                }
                if matches!(b, "abi" | "bytes" | "string") {
                    return CallKind::Builtin;
                }
                if let Some(d) = p.contract(b) {
                    // `L.f` or a base's `B.f`; `I.f` of an interface names no code
                    return if d.kind.is_interface() {
                        CallKind::Builtin
                    } else {
                        CallKind::Internal(m.to_string())
                    };
                }
                if p.udvts.contains_key(b) && matches!(m, "wrap" | "unwrap") {
                    return CallKind::Builtin;
                }
            }
            if matches!(m, "call" | "delegatecall" | "staticcall" | "transfer" | "send") {
                return CallKind::External;
            }
            // `x.f(..)`: the function the compiler resolves it to, where it has the answer. A
            // library function (attached by `using for`) runs here; a function of a contract or an
            // interface is an external call; a call it resolves to no function is a builtin's
            // (`push`, `pop`) or unknown.
            if let Some(names) = &p.names {
                let lib = |item: Span| {
                    p.contracts.iter().any(|l| {
                        l.kind == ast::ContractKind::Library
                            && l.funcs.iter().any(|f| f.span == item)
                    })
                };
                return match names.callee(callee.span) {
                    Some(r) if lib(r.item) => CallKind::Internal(m.to_string()),
                    Some(_) => CallKind::External,
                    None if matches!(m, "push" | "pop") => CallKind::Builtin,
                    None => CallKind::Unknown,
                };
            }
            // Without the compiler's names neither the receiver's binding nor its type is known
            // (a parameter may shadow a state array of its spelling, and `using for` may attach a
            // function of the member's name), so any other member call may be an external one.
            CallKind::External
        }
        _ => CallKind::Unknown,
    }
}

/// Whether an argument of one of `f`'s modifiers assigns its parameter `name` (before the body
/// runs).
fn modifier_args_assign(f: &Func<'_>, name: &str) -> bool {
    let mut hit = false;
    for m in f.item.header.modifiers.iter() {
        for a in m.arguments.exprs() {
            walk::sub_exprs(a, &mut |x| {
                let target = match &x.kind {
                    ExprKind::Assign(t, ..) | ExprKind::Delete(t) => Some(t),
                    ExprKind::Unary(op, t)
                        if matches!(
                            op.kind,
                            UnOpKind::PreInc
                                | UnOpKind::PreDec
                                | UnOpKind::PostInc
                                | UnOpKind::PostDec
                        ) =>
                    {
                        Some(t)
                    }
                    _ => None,
                };
                if let Some(t) = target
                    && walk::root_idents(t).iter().any(|i| i.as_str() == name)
                {
                    hit = true;
                }
            });
        }
    }
    hit
}

/// Why keccak256 under a quantifier is refused, its hashed bytes encoding binders of types `tys`
/// directly (None when they are not a direct encoding of distinct binders, which leaves their
/// number of distinct values unknown).
/// Such a spec states a property of keccak256 for every value of the binders, such as that equal
/// hashes have equal inputs: in Lean keccak256 is the real function, which cannot be shown to have
/// it, and over more inputs than its 2^256 outputs it has collisions, so injectivity is false.
/// solar-verify holds such a spec only under its trusted keccak model.
fn keccak_quantified(tys: Option<&[&Ty]>) -> String {
    let bits = |t: &&Ty| match t {
        Ty::Uint(n) | Ty::Int(n) | Ty::Bytes(n) => Some(u64::from(*n)),
        Ty::Addr | Ty::Contract(_) => Some(160),
        Ty::Bool => Some(1),
        _ => None,
    };
    let total: Option<u64> = tys.and_then(|tys| tys.iter().map(bits).sum());
    let domain = match total {
        Some(b) if b > 256 => format!(
            " The hashed bytes range over 2^{b} values of the binders, more than keccak256's 2^256 outputs: collisions exist, so injectivity over them is false."
        ),
        Some(b) => format!(" The hashed bytes range over 2^{b} values of the binders."),
        None => String::new(),
    };
    format!(
        "keccak256 under a quantifier states a property of keccak256 over every value of the binders (such as injectivity), which keccak256 cannot be shown to have.{domain} solar-verify holds it only under its trusted keccak model; not exported"
    )
}

/// Why a keccak256 term is exported only as a whole side of an equation that an ensures states
/// positively. solar-verify's trusted keccak model makes keccak256 injective, so a claim that
/// keccak256 is (or a comparison, a disjunction, a requires or a mapping key that holds only if it
/// is) can verify there, while in Lean keccak256 is the real function, which cannot be shown to be
/// injective and has collisions. An equation of keccak256 terms rests only on equal inputs having
/// equal hashes, which the real function has.
fn keccak_side() -> String {
    "keccak256 outside a whole side of an equation an ensures states (the ensures itself, an operand of its `&&` or the consequent of its `==>`): such a claim can rest on solar-verify's trusted keccak model, which makes keccak256 injective, and keccak256 cannot be shown to be; not exported".into()
}

/// The depth of nested spec function calls, with the functions in the order `spec_fn` exports
/// them (callees first): each one more than its deepest callee.
fn fuel(fns: &[SpecFnOut]) -> usize {
    let mut depth: FxHashMap<&str, usize> = FxHashMap::default();
    for f in fns {
        let d = fns
            .iter()
            .filter(|g| f.body.contains(&format!(".call {:?}", g.name)))
            .map(|g| depth.get(g.name.as_str()).copied().unwrap_or(0))
            .max()
            .unwrap_or(0);
        depth.insert(&f.name, d + 1);
    }
    depth.values().copied().max().unwrap_or(0)
}

/// Lays out a contract's state variables: the slot of each of `c.state`'s, by position (None for
/// one not in storage). Keyed by declaration, not name: a base's private variable and a derived
/// contract's of the same name each keep their own slot.
fn layout(p: &Program<'_>, c: &Contract<'_>, sp: Span) -> R<Vec<Option<Slot>>> {
    let stored = |s: &StateVar<'_>| !s.ghost && !s.constant && !s.immutable && !s.transient;
    let tys: Vec<Ty> = c.state.iter().filter(|s| stored(s)).map(|s| s.ty.clone()).collect();
    let (pos, _) = pack(p, &tys, sp)?;
    let mut pos = pos.into_iter();
    Ok(c.state
        .iter()
        .map(|s| {
            stored(s).then(|| {
                let (slot, offset) = pos.next().expect("a position for each stored variable");
                Slot { slot, offset, ty: s.ty.clone() }
            })
        })
        .collect())
}

/// The state variable `n` names in `c`'s hierarchy, if any: a contract's declaration shadows a
/// file-level constant (`file_consts`) of that name. Refused when two declarations of the
/// hierarchy share the name (entries with equal spans are one variable).
fn unique_state<'p, 'a>(
    c: &'p Contract<'a>,
    n: &str,
    file_consts: &[Span],
    sp: Span,
) -> R<Option<&'p StateVar<'a>>> {
    let at_file = |s: &StateVar<'_>| file_consts.contains(&s.span);
    let own = c.state.iter().any(|s| shown(s) == n && !at_file(s));
    let mut vars = c.state.iter().filter(|s| shown(s) == n && (!own || !at_file(s)));
    let first = vars.next();
    if let Some(a) = first
        && vars.any(|b| b.span != a.span)
    {
        return Err((
            sp,
            format!(
                "`{n}` names more than one state variable in `{}`'s hierarchy (such as a base's private variable and another of that name)",
                c.name
            ),
        ));
    }
    Ok(first)
}

/// Whether `f`'s body may assign its parameter `name`: an assignment (to it, or to a tuple that
/// holds it), increment or `delete` of it anywhere in the body, or any inline assembly (whose Yul
/// assignments are not graded here). An identifier of that name that the compiler resolves to
/// another declaration (a local that shadows the parameter) is not the parameter.
fn assigns(f: &Func<'_>, name: &str, names: Option<&Names>) -> bool {
    let Some(body) = &f.item.body else { return false };
    let decl = f
        .item
        .header
        .parameters
        .vars
        .iter()
        .find_map(|v| v.name.filter(|n| n.as_str() == name).map(|n| n.span));
    let other =
        |at: Span| names.zip(decl).is_some_and(|(ns, d)| ns.decl_of(at).is_some_and(|u| u != d));
    let mut hit = false;
    for s in body.stmts.iter() {
        walk::all_stmts(s, &mut |st| {
            if matches!(st.kind, StmtKind::Assembly(..)) {
                hit = true;
            }
            walk::stmt_exprs(st, &mut |e| {
                walk::sub_exprs(e, &mut |x| {
                    let target = match &x.kind {
                        ExprKind::Assign(t, ..) | ExprKind::Delete(t) => Some(t),
                        ExprKind::Unary(op, t)
                            if matches!(
                                op.kind,
                                UnOpKind::PreInc
                                    | UnOpKind::PreDec
                                    | UnOpKind::PostInc
                                    | UnOpKind::PostDec
                            ) =>
                        {
                            Some(t)
                        }
                        _ => None,
                    };
                    // The variables the target writes: its root, or each element's of a tuple.
                    if let Some(t) = target
                        && walk::root_idents(t).iter().any(|i| i.as_str() == name && !other(i.span))
                    {
                        hit = true;
                    }
                });
            });
        });
    }
    hit
}

/// Each spec function as a Lean `SpecFn` record.
fn spec_fns_text(fns: &[SpecFnOut]) -> Vec<String> {
    fns.iter()
        .map(|f| {
            let ps: Vec<String> = f.params.iter().map(|(n, t)| format!("({}, {t})", q(n))).collect();
            format!(
                "{{ name := {},\n      params := [{}],\n      ret := {},\n      body := {},\n      isOpaque := {} }}",
                q(&f.name),
                ps.join(", "),
                f.ret,
                f.body,
                f.opaque
            )
        })
        .collect()
}

/// Lean list items, one per line (`[]` for none).
fn block(items: &[String]) -> String {
    if items.is_empty() { "[]".into() } else { format!("[\n    {}]", items.join(",\n    ")) }
}

fn q(s: &str) -> String {
    format!("{s:?}")
}

fn list(ts: &[String]) -> String {
    if ts.is_empty() {
        "[]".to_string()
    } else {
        let ts: Vec<String> = ts.iter().map(|t| paren(t)).collect();
        format!("[\n        {}]", ts.join(",\n        "))
    }
}

/// Exports `program`'s specs, or the first construct that cannot be exported.
pub(crate) fn export(program: &Program<'_>, unit: &SourceUnit<'_>, opts: &Opts) -> R<String> {
    let mut bytes_keys = vec![];
    let file_consts: Vec<Span> = unit
        .items
        .iter()
        .filter_map(|it| match &it.kind {
            ItemKind::Variable(v) => Some(v.span),
            _ => None,
        })
        .collect();
    for item in unit.items.iter() {
        if let ItemKind::Contract(c) = &item.kind {
            for it in c.body.iter() {
                if let ItemKind::Variable(v) = &it.kind
                    && bytes_key(&v.ty)
                    && let Some(n) = v.name
                {
                    bytes_keys.push(n.as_str().to_string());
                }
            }
        }
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "import Verify.Spec.Contract\n\n/-!\nSpecs of `{}`, exported by solar-verify {} with `--emit-lean-spec`.\nGenerated: do not edit.\n-/\n\nnamespace {}\n\nopen SolidCore.Spec\n",
        opts.source,
        env!("CARGO_PKG_VERSION"),
        opts.module
    );
    let opts_txt: Vec<String> = opts.options.iter().map(|o| q(o)).collect();
    let _ = writeln!(
        out,
        "/-- What the specs were exported from and are about. -/\ndef manifest : Manifest :=\n  {{ source := {},\n    sourceSha256 := {},\n    compiler := {},\n    options := [{}],\n    bytecodeSha256 := {} }}\n",
        q(&opts.source),
        q(&opts.source_sha256),
        q(&opts.compiler),
        opts_txt.join(", "),
        q(&opts.bytecode_sha256)
    );
    let mut trusted: Vec<String> = vec![];
    for c in program.contracts.iter().filter(|c| !c.kind.is_interface() && !c.kind.is_library()) {
        let csp = c.funcs.first().map(|f| f.item.header.span).unwrap_or(Span::DUMMY);
        let lay = layout(program, c, csp)?;
        let mut cx = Cx {
            p: program,
            c,
            layout: &lay,
            bytes_keys: &bytes_keys,
            f: None,
            bound: vec![],
            bound_tys: vec![],
            quants: vec![],
            ghost_rhs: false,
            in_fn: false,
            hash_pos: false,
            hash_side: false,
            hashed: false,
            lets: vec![],
            allow_old: false,
            allow_result: false,
            fns: vec![],
            visiting: vec![],
            scope: None,
            file_consts: &file_consts,
            names: program.names.as_ref(),
            at: Span::DUMMY,
        };
        // Contract invariants, then struct invariants over every stored value of the struct.
        let mut invs = vec![];
        for s in &c.invariants {
            // Each is written on the contract of the hierarchy that declares it: the first, bases
            // first, whose own invariants include it (None, file level, if none does).
            cx.scope = c
                .lin
                .iter()
                .find(|cn| {
                    program
                        .contract(cn)
                        .is_some_and(|d| d.invariants.iter().any(|t| t.span == s.span))
                })
                .cloned();
            cx.at = s.span;
            invs.push(cx.term(s.expr)?);
        }
        for sv in c.state.iter().filter(|s| !s.ghost && !s.constant && !s.immutable) {
            let (sn, key) = match &sv.ty {
                Ty::Struct(sn) => (sn.clone(), None),
                Ty::Map(k, v) if matches!(&**v, Ty::Struct(_)) => {
                    let Ty::Struct(sn) = &**v else { unreachable!() };
                    (sn.clone(), Some((**k).clone()))
                }
                ty => {
                    if let Some(sn) = struct_inside(ty)
                        && program.struct_invs.contains_key(&sn)
                    {
                        return Err((
                            csp,
                            format!(
                                "invariant of struct `{sn}` stored in `{}`: only struct and mapping-of-struct variables are exported",
                                shown(sv)
                            ),
                        ));
                    }
                    continue;
                }
            };
            let Some(sinvs) = program.struct_invs.get(&sn) else { continue };
            for s in sinvs {
                // Written on the struct, where it is declared.
                cx.scope = program.scope_at(s.span);
                cx.at = s.span;
                invs.push(struct_inv(&mut cx, sv, &sn, key.as_ref(), s)?);
            }
        }
        // Function specs, for every external entry point.
        let mut specs = vec![];
        let mut spec_fns: Vec<(&Func<'_>, u32, String)> = vec![];
        for f in c
            .funcs
            .iter()
            .filter(|f| f.is_entry() && !f.item.kind.is_constructor() && f.item.body.is_some())
        {
            let sp = f.item.header.span;
            if let Some(ck) = f.checks.first() {
                return Err((
                    ck.span,
                    "`@custom:check` is enforced only by --instrument: not exported".into(),
                ));
            }
            if f.trusted {
                trusted.push(format!("trusted function {}.{}", c.name, f.name));
            }
            if f.requires.is_empty()
                && f.ensures.is_empty()
                && f.succeeds.is_empty()
                && invs.is_empty()
            {
                continue;
            }
            let mut params = vec![];
            for (i, v) in f.item.header.parameters.vars.iter().enumerate() {
                // A dynamic `bytes` or `string` parameter is exported as its ABI head word (the
                // offset of its data, any uint256), so the call still decodes; its contents are not
                // in the spec language, so a spec that reads the parameter is refused.
                if matches!(
                    v.ty.kind,
                    TypeKind::Elementary(ElementaryType::Bytes | ElementaryType::String)
                ) {
                    if let Some((pn, _)) = f.params.get(i)
                        && f.requires
                            .iter()
                            .chain(&f.ensures)
                            .chain(&f.succeeds)
                            .any(|s| mentions(s, pn))
                    {
                        return Err((
                            v.span,
                            format!("a spec reads dynamic parameter `{pn}`: not exported"),
                        ));
                    }
                    params.push("(.uint 256)".to_string());
                    continue;
                }
                params.push(abi_ty(program, v, v.span)?);
            }
            let mut rets = vec![];
            if let Some(rs) = &f.item.header.returns {
                for v in rs.vars.iter() {
                    rets.push(abi_ty(program, v, v.span)?);
                }
            }
            // solar-verify's postconditions read a value parameter as the caller passed it, so an
            // ensures reads the argument (`.arg`) even where the body reassigns the parameter. A
            // reference parameter the body may write (as `Vc::writes_back` says) holds its final
            // contents there, which no observable shows.
            for (v, (pn, ty)) in f.item.header.parameters.vars.iter().zip(&f.params) {
                let reference = v.data_location == Some(ast::DataLocation::Storage)
                    || v.data_location == Some(ast::DataLocation::Memory)
                        && matches!(ty, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque);
                if reference
                    && assigns(f, pn, program.names.as_ref())
                    && f.ensures.iter().any(|s| mentions(s, pn))
                {
                    return Err((
                        sp,
                        format!(
                            "an ensures reads reference parameter `{pn}`, which the body writes"
                        ),
                    ));
                }
            }
            cx.f = Some(f);
            let requires = specs_of(&mut cx, &f.requires, false)?;
            let ensures = specs_of(&mut cx, &f.ensures, true)?;
            let succeeds = specs_of(&mut cx, &f.succeeds, false)?;
            cx.f = None;
            let sig = f
                .item
                .header
                .parameters
                .vars
                .iter()
                .map(|v| abi_name(program, v))
                .collect::<Option<Vec<_>>>()
                .ok_or((sp, "parameter type without an ABI name".to_string()))?;
            let sel = selector(&format!("{}({})", f.name, sig.join(",")));
            spec_fns.push((f, sel, format!("{}.{}({})", c.name, f.name, sig.join(","))));
            let payable = f.item.header.state_mutability() == ast::StateMutability::Payable;
            specs.push(format!(
                "{{ name := {},\n      selector := 0x{sel:08x},\n      params := [{}],\n      rets := [{}],\n      payable := {payable},\n      requires := {},\n      ensures := {},\n      succeedsIf := {} }}",
                q(&format!("{}.{}", c.name, f.name)),
                params.join(", "),
                rets.join(", "),
                list(&requires),
                list(&ensures),
                list(&succeeds)
            ));
        }
        let ghosts: Vec<String> =
            c.state.iter().filter(|s| s.ghost_decl.is_some()).map(|s| q(&s.name)).collect();
        // Each exported function's ghost updates (and the constructor's), or why not.
        let mut ghost_out = vec![];
        let mut ghost_refused = vec![];
        let mut ctor_ghost = None;
        if !ghosts.is_empty() {
            let reach = GhostReach::new(program, c);
            for (f, sel, sig) in &spec_fns {
                match cx.ghost_sets(f, &reach) {
                    Ok(sets) => ghost_out.push(format!(
                        "({}, 0x{sel:08x}, [{}])",
                        q(&format!("{}.{}", c.name, f.name)),
                        sets.join(",\n        ")
                    )),
                    Err((_, why)) => ghost_refused.push(format!("({}, {})", q(sig), q(&why))),
                }
            }
            if let Some(f) =
                c.funcs.iter().find(|f| f.item.kind.is_constructor() && f.item.body.is_some())
            {
                match cx.ghost_sets(f, &reach) {
                    Ok(sets) => ctor_ghost = Some(sets),
                    Err((_, why)) => ghost_refused.push(format!(
                        "({}, {})",
                        q(&format!("{}.constructor", c.name)),
                        q(&why)
                    )),
                }
            }
        }
        // The constructor's own specs, or why not.
        let ctor_spec = c
            .funcs
            .iter()
            .find(|f| f.item.kind.is_constructor() && f.contract == c.name)
            .filter(|f| !f.requires.is_empty() || !f.ensures.is_empty() || !f.succeeds.is_empty())
            .map(|f| {
                // Its spec functions are its own, never the bundle's: the bundle of the call specs
                // stays as it is.
                let saved = std::mem::take(&mut cx.fns);
                let r = ctor_spec(&mut cx, program, f);
                let own = std::mem::replace(&mut cx.fns, saved);
                let own_fuel = fuel(&own);
                r.map(|t| (t, own, own_fuel))
            });
        let fuel = fuel(&cx.fns);
        let fns_txt = spec_fns_text(&cx.fns);
        let invs: Vec<String> = invs.iter().map(|t| paren(t)).collect();
        let _ = writeln!(
            out,
            "/-- The specs of `{name}`. -/\ndef {name} : Bundle where\n  fuel := {fuel}\n  spec :=\n  {{ name := {},\n    fns := [\n    {}],\n    invariants := [\n    {}],\n    ghosts := [{}],\n    specs := [\n    {}] }}\n\n/-- Every spec function call resolves and nests within the fuel. -/\ntheorem {name}_wf : {name}.WF = true := by decide +kernel\n",
            q(&c.name),
            fns_txt.join(",\n    "),
            invs.join(",\n    "),
            ghosts.join(", "),
            specs.join(",\n    "),
            name = c.name,
        );
        match ctor_spec {
            Some(Ok((t, own, own_fuel))) => {
                let _ = writeln!(
                    out,
                    "/-- `{name}`'s constructor spec: the spec functions it calls and their fuel, its parameters'\nABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),\nthe deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a\npre-state (`old` is refused). -/\ndef {name}_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=\n  ([{}], {}, {})\n",
                    spec_fns_text(&own).join(",\n    "),
                    own_fuel,
                    &t[1..t.len() - 1],
                    name = c.name,
                );
            }
            Some(Err((_, why))) => {
                let _ = writeln!(
                    out,
                    "/-- Why `{name}`'s constructor spec is not exported. -/\ndef {name}_ctorRefused : String := {}\n",
                    q(&why),
                    name = c.name,
                );
            }
            None => {}
        }
        if !ghosts.is_empty() {
            let _ = writeln!(
                out,
                "/-- The complete ghost transition of each of `{name}`'s exported functions, by name and\nselector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,\nwhich reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost\nstate the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A\nfunction listed with none leaves the ghost state as it was. -/\ndef {name}_ghostSets : List (String × Nat × List (String × List Term × Term)) := {}\n\n/-- The functions (by signature) whose ghost transition is not stated, with why. -/\ndef {name}_ghostRefused : List (String × String) := {}\n",
                block(&ghost_out),
                block(&ghost_refused),
                name = c.name,
            );
            if let Some(sets) = &ctor_ghost {
                let _ = writeln!(
                    out,
                    "/-- The constructor's ghost transition, from `Ghost.zero`, as `{name}_ghostSets`'s. -/\ndef {name}_ctorGhostSets : List (String × List Term × Term) := {}\n",
                    block(sets),
                    name = c.name,
                );
            }
        }
    }
    let mut assumes: Vec<String> = program
        .stmt_specs
        .values()
        .flatten()
        .filter(|(tag, _)| tag == "assume")
        .map(|(_, s)| format!("@custom:assume {}", s.text))
        .collect();
    assumes.sort();
    trusted.extend(assumes);
    let trusted: Vec<String> = trusted.iter().map(|t| q(t)).collect();
    let _ = writeln!(
        out,
        "/-- Trusted-base items these specs' proofs rely on beyond the verdict\n(`SolidCore.Spec.Assumptions`). -/\ndef trusted : List String := [{}]\n\nend {}",
        trusted.join(", "),
        opts.module
    );
    Ok(out)
}

fn specs_of<'p, 'a>(cx: &mut Cx<'p, 'a>, list: &[Spec<'a>], post: bool) -> R<Vec<String>> {
    cx.allow_old = post;
    cx.allow_result = post;
    // Each is written where its tag is, such as on a function of a base or an interface.
    let r = list
        .iter()
        .map(|s| {
            cx.scope = cx.p.scope_at(s.span);
            cx.at = s.span;
            // An ensures holds positively; a requires or succeeds-if is also a hypothesis.
            cx.hash_pos = post;
            cx.term(s.expr)
        })
        .collect::<R<Vec<_>>>();
    cx.allow_old = false;
    cx.allow_result = false;
    r
}

fn struct_inside(ty: &Ty) -> Option<String> {
    match ty {
        Ty::Struct(n) => Some(n.clone()),
        Ty::Map(_, v) | Ty::Arr(v, _) => struct_inside(v),
        _ => None,
    }
}

/// A struct invariant over the struct stored in `var`, or in every entry of the mapping `var`
/// (keyed by `key`): its field names read the stored fields.
fn struct_inv<'p, 'a>(
    cx: &mut Cx<'p, 'a>,
    var: &StateVar<'a>,
    sn: &str,
    key: Option<&Ty>,
    s: &Spec<'a>,
) -> R<String> {
    let sp = s.span;
    let base = cx.slot(var).ok_or((sp, format!("no slot for `{}`", var.name)))?;
    let place = match key {
        None => format!(".slot {}", base.slot),
        Some(_) => format!(".entry (.slot {}) (.var \"__key\")", base.slot),
    };
    let fields = cx.p.struct_fields(sn).ok_or((sp, format!("unknown struct `{sn}`")))?.clone();
    let tys: Vec<Ty> = fields.iter().map(|f| f.1.clone()).collect();
    let (pos, _) = pack(cx.p, &tys, sp)?;
    let mut fld = vec![];
    for (i, (n, ty)) in fields.iter().enumerate() {
        let (slot, off) = pos[i];
        let v = Val::Place {
            place: format!(".offset ({place}) (.lit {slot})"),
            offset: format!(".lit {off}"),
            ty: ty.clone(),
        };
        fld.push((n.clone(), cx.value(v, sp)?));
    }
    // Bind the field names as variables of the fields' types, then replace each by the field's
    // stored value.
    cx.bound.extend(fld.iter().map(|f| f.0.clone()));
    cx.bound_tys.extend(tys.iter().cloned());
    let r = cx.term(s.expr);
    cx.bound.truncate(cx.bound.len() - fld.len());
    cx.bound_tys.truncate(cx.bound_tys.len() - fld.len());
    let mut t = r?;
    for (n, v) in &fld {
        t = t.replace(&format!(".var {n:?}"), &paren(v));
    }
    Ok(match key {
        None => t,
        Some(k) => format!(".all \"__key\" {} {}", lean_ty(k, sp)?, paren(&t)),
    })
}

/// Whether a spec mentions an identifier.
fn mentions(s: &Spec<'_>, name: &str) -> bool {
    let mut hit = false;
    walk::sub_exprs(s.expr, &mut |x| {
        if matches!(&x.kind, ExprKind::Ident(i) if i.as_str() == name) {
            hit = true;
        }
    });
    hit
}

/// The canonical ABI name of a parameter's type.
fn abi_name<'a>(p: &Program<'a>, v: &'a ast::VariableDefinition<'a>) -> Option<String> {
    Some(match &v.ty.kind {
        TypeKind::Elementary(ElementaryType::FixedBytes(n)) => format!("bytes{}", n.bytes()),
        TypeKind::Elementary(ElementaryType::Bytes) => "bytes".into(),
        TypeKind::Elementary(ElementaryType::String) => "string".into(),
        _ => match crate::vc::ty_of(p, &[], &v.ty) {
            Ty::Bool => "bool".into(),
            Ty::Uint(n) => format!("uint{n}"),
            Ty::Int(n) => format!("int{n}"),
            Ty::Addr | Ty::Contract(_) => "address".into(),
            Ty::Enum(..) => "uint8".into(),
            _ => return None,
        },
    })
}

/// The 4-byte selector of a signature.
fn selector(sig: &str) -> u32 {
    let h = alloy_primitives::keccak256(sig.as_bytes());
    u32::from_be_bytes([h[0], h[1], h[2], h[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors() {
        assert_eq!(selector("transfer(address,uint256)"), 0xa9059cbb);
    }
}
