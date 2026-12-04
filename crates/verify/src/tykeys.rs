//! User-defined types keyed by their declaration, from the compiler's names (see `crate::hir`).
//!
//! Without the compiler, structs, enums and user-defined value types are keyed by their name, so
//! two declarations of one name are told apart only by a contract-qualified name, and otherwise
//! refused (`prog::refuse_ambiguous`). With it, each type name and type expression of code names
//! one declaration, and each declaration has a key of its own:
//!
//! - its bare name when no other declaration (of any kind) has that name, so the obligations,
//!   counterexamples and exports of a program without shared names are those of name mode;
//! - else `C.Name` for one a contract `C` declares, and `Name@<offset>` for a file-level one: no
//!   declaration of a shared name keeps the bare name, so a lookup by spelling (a spec, which has
//!   no HIR, or code the compiler gave no answer for) finds none of them and fails closed.
//!
//! Contracts keep their names. [`TypeKeys::new`] gives up (None, and the program is keyed by
//! name) when a contract shares its name with another declaration, when two keys would collide,
//! or when the compiler's declarations are not exactly the program's.

use crate::hir::{Names, TypeKind};
use solar_parse::{
    ast,
    interface::{
        Span,
        data_structures::map::{FxHashMap, FxHashSet},
    },
};

/// A struct, enum or user-defined value type the program declares, as the AST has it.
pub(crate) struct Decl {
    pub kind: TypeKind,
    pub name: String,
    /// Its name's span.
    pub span: Span,
}

/// What a type name or type expression names.
#[derive(Clone, Debug)]
pub(crate) struct TypeRef {
    pub kind: TypeKind,
    /// The declaration's key (a contract's name, for a contract).
    pub key: String,
}

/// See the module docs.
#[derive(Default, Debug)]
pub(crate) struct TypeKeys {
    /// Span of every type name and type expression of code that names a user-defined type.
    at: FxHashMap<Span, TypeRef>,
    /// Name span of every struct, enum and user-defined value type -> its key.
    keys: FxHashMap<Span, String>,
    /// Names that several declarations share.
    pub shared: FxHashSet<String>,
}

impl TypeKeys {
    /// The keys of `decls` (every struct, enum and user-defined value type of the program) by
    /// the compiler's `names`; None where they do not map (see the module docs).
    pub(crate) fn new(names: &Names, decls: &[Decl]) -> Option<Self> {
        if names.keys_types_by_name() {
            return None;
        }
        let hir: Vec<_> = names.type_decls().collect();
        // The compiler's declarations, other than contracts, are exactly the program's.
        let mut theirs: Vec<(Span, TypeKind, &str)> = hir
            .iter()
            .filter(|(_, d)| d.kind != TypeKind::Contract)
            .map(|(s, d)| (*s, d.kind, d.name.as_str()))
            .collect();
        let mut ours: Vec<(Span, TypeKind, &str)> =
            decls.iter().map(|d| (d.span, d.kind, d.name.as_str())).collect();
        theirs.sort_by_key(|(s, ..)| (s.lo(), s.hi()));
        ours.sort_by_key(|(s, ..)| (s.lo(), s.hi()));
        ours.dedup_by_key(|(s, ..)| *s);
        if theirs != ours {
            return None;
        }
        let mut count: FxHashMap<&str, usize> = FxHashMap::default();
        for (_, d) in &hir {
            *count.entry(d.name.as_str()).or_default() += 1;
        }
        let shared: FxHashSet<String> =
            count.iter().filter(|(_, n)| **n > 1).map(|(n, _)| n.to_string()).collect();
        // A contract keeps its name, which must then be its own.
        if hir.iter().any(|(_, d)| d.kind == TypeKind::Contract && shared.contains(&d.name)) {
            return None;
        }
        let mut taken: FxHashSet<String> = hir
            .iter()
            .filter(|(_, d)| d.kind == TypeKind::Contract)
            .map(|(_, d)| d.name.clone())
            .collect();
        let mut keys = FxHashMap::default();
        for (s, d) in &hir {
            if d.kind == TypeKind::Contract {
                continue;
            }
            let key = if !shared.contains(&d.name) {
                d.name.clone()
            } else {
                match &d.container {
                    Some(c) => format!("{c}.{}", d.name),
                    None => format!("{}@{}", d.name, s.lo().0),
                }
            };
            if !taken.insert(key.clone()) {
                return None;
            }
            keys.insert(*s, key);
        }
        let mut at = FxHashMap::default();
        for (r, d) in names.type_refs() {
            let decl = names.type_decl(d)?;
            let key = match decl.kind {
                TypeKind::Contract => decl.name.clone(),
                _ => keys.get(&d)?.clone(),
            };
            at.insert(r, TypeRef { kind: decl.kind, key });
        }
        Some(Self { at, keys, shared })
    }

    /// What the type name or type expression at `span` names.
    pub(crate) fn at(&self, span: Span) -> Option<&TypeRef> {
        self.at.get(&span)
    }

    /// The key of the struct, enum or user-defined value type declared with its name at `decl`.
    pub(crate) fn key(&self, decl: Span) -> Option<&str> {
        self.keys.get(&decl).map(String::as_str)
    }

    /// The keys of the user-defined types `t` names, in order (`?` where the compiler gave no
    /// answer): two types written alike that name different declarations differ here.
    pub(crate) fn keys_in(&self, t: &ast::Type<'_>) -> String {
        let mut out = String::new();
        self.push_keys(t, &mut out);
        out
    }

    fn push_keys(&self, t: &ast::Type<'_>, out: &mut String) {
        match &t.kind {
            ast::TypeKind::Custom(_) => {
                out.push('#');
                out.push_str(self.at(t.span).map_or("?", |r| r.key.as_str()));
            }
            ast::TypeKind::Mapping(m) => {
                self.push_keys(&m.key, out);
                self.push_keys(&m.value, out);
            }
            ast::TypeKind::Array(a) => self.push_keys(&a.element, out),
            ast::TypeKind::Function(f) => {
                for v in f.parameters.iter().chain(f.returns().iter()) {
                    self.push_keys(&v.ty, out);
                }
            }
            ast::TypeKind::Elementary(_) => {}
        }
    }
}
