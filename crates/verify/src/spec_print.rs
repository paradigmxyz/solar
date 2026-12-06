//! The Lean text of a spec export: renders solar-verify's `spec_export` document
//! ([`SpecExport`]) as the Lean module `--emit-lean-spec` writes, over solidity-lean's
//! `SolidCore.Spec`.
//!
//! `--emit-lean-spec` builds the specs as the schema's typed tree (`spec_lean`), writes that
//! tree as JSON, reads the JSON back and renders this text from what it read, so the module and
//! `--emit-spec-json`'s document say the same thing. One thing the module shows is not a field
//! of the document; [`LeanOnly`] holds it (see `crates/verify/README.md`).
//!
//! `def C : Bundle` is rendered from every field of the document's bundle, writing a function's
//! `ghostSets` and the contract's `ctor` only when they are not at their Lean defaults (`[]`,
//! `none`), where solar-verify's export leaves them: a bundle that holds either renders as
//! another bundle than the module states. The constants beside the bundle (`C_ghostSets`,
//! `C_ctor`, `C_ctorGhostSets`...) are rendered from the document's other fields.
//!
//! This file depends on the schema and the standard library only: the tests include it to render
//! a document they read.

use solar_certify_schema::spec::{
    BinOp, CtorSpec, EnvVar, FnSpec, GhostSet, Place, SpecExport, SpecFn, Term, Ty, UnOp,
};
use std::fmt::Write;

/// What a contract's module shows that its `ContractExport` does not hold. A document alone
/// renders with the default: no struct invariant fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeanOnly {
    /// For each invariant (by position), the field reads a struct invariant's field names stand
    /// for: the module writes each in one more pair of parentheses.
    pub fields: Vec<(usize, Vec<Term>)>,
}

/// The 4-byte selector of a signature.
pub(crate) fn selector(sig: &str) -> u32 {
    let h = alloy_primitives::keccak256(sig.as_bytes());
    u32::from_be_bytes([h[0], h[1], h[2], h[3]])
}

/// A Lean string literal of any text: the characters as they are, with only quotes, backslashes
/// and control characters escaped (`\xHH`), which Lean reads back as the same text. Rust's debug
/// quoting writes some characters, such as a combining accent, as `\u{..}`, which Lean rejects.
pub(crate) fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn paren(s: &str) -> String {
    format!("({s})")
}

/// The source path as the module's doc comment shows it: in backticks, or, when the path holds
/// `/-` or `-/` (which would open or close a Lean comment), a pointer to `manifest.source`,
/// which states it as a string literal.
fn doc_source(path: &str) -> String {
    if path.contains("/-") || path.contains("-/") {
        "the file `manifest.source` names".into()
    } else {
        format!("`{path}`")
    }
}

/// A Lean `Ty`.
pub(crate) fn ty(t: &Ty) -> String {
    match t {
        Ty::Bool => ".bool".into(),
        Ty::Uint { bits } => format!("(.uint {bits})"),
        Ty::Int { bits } => format!("(.int {bits})"),
        Ty::Address => ".address".into(),
        Ty::FixedBytes { n } => format!("(.fixedBytes {n})"),
        Ty::Enum { count } => format!("(.enum {count})"),
        Ty::Math => ".math".into(),
    }
}

fn env(v: EnvVar) -> &'static str {
    match v {
        EnvVar::Sender => ".sender",
        EnvVar::Value => ".value",
        EnvVar::Timestamp => ".timestamp",
        EnvVar::SelfAddress => ".self",
        EnvVar::Time => ".time",
    }
}

fn un(op: UnOp) -> &'static str {
    match op {
        UnOp::Neg => "neg",
        UnOp::Not => "not",
    }
}

fn bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Mod => "mod",
        BinOp::Pow => "pow",
        BinOp::Band => "band",
        BinOp::Bor => "bor",
        BinOp::Bxor => "bxor",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::Lt => "lt",
        BinOp::Le => "le",
        BinOp::Gt => "gt",
        BinOp::Ge => "ge",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Implies => "implies",
    }
}

/// Renders terms, writing `fields` (a struct invariant's field reads) in one more pair of
/// parentheses.
#[derive(Clone, Copy, Default)]
pub(crate) struct Printer<'t> {
    fields: &'t [Term],
}

impl<'t> Printer<'t> {
    /// A term.
    pub(crate) fn term(self, t: &Term) -> String {
        let s = self.bare(t);
        if self.fields.contains(t) { paren(&s) } else { s }
    }

    fn arg(self, t: &Term) -> String {
        paren(&self.term(t))
    }

    fn args(self, ts: &[Term]) -> String {
        let ts: Vec<String> = ts.iter().map(|t| self.arg(t)).collect();
        format!("[{}]", ts.join(", "))
    }

    fn bare(self, t: &Term) -> String {
        match t {
            Term::Lit { v } => format!(".lit {v}"),
            Term::Arg { i } => format!(".arg {i}"),
            Term::Ret { i } => format!(".ret {i}"),
            Term::Var { name } => format!(".var {}", q(name)),
            Term::Env { v } => format!(".env {}", env(*v)),
            Term::Load { place, offset, size, ty: t } => {
                format!(".load {} {} {size} {}", paren(&self.place(place)), self.arg(offset), ty(t))
            }
            Term::Len { place } => format!(".len {}", paren(&self.place(place))),
            Term::Ghost { name, keys } => format!(".ghost {} {}", q(name), self.args(keys)),
            Term::Old { e } => format!(".old {}", self.arg(e)),
            Term::Un { op, e } => format!(".un .{} {}", un(*op), self.arg(e)),
            Term::Bin { op, a, b } => format!(".bin .{} {} {}", bin(*op), self.arg(a), self.arg(b)),
            Term::Shl { e, k } => format!(".shl {} {k}", self.arg(e)),
            Term::Shr { e, k } => format!(".shr {} {k}", self.arg(e)),
            Term::Ite { c, a, b } => {
                format!(".ite {} {} {}", self.arg(c), self.arg(a), self.arg(b))
            }
            Term::All { x, ty: t, body } => format!(".all {} {} {}", q(x), ty(t), self.arg(body)),
            Term::Ex { x, ty: t, body } => format!(".ex {} {} {}", q(x), ty(t), self.arg(body)),
            Term::Call { r#fn, args } => format!(".call {} {}", q(r#fn), self.args(args)),
        }
    }

    /// A place.
    pub(crate) fn place(self, p: &Place) -> String {
        match p {
            Place::Slot { n } => format!(".slot {n}"),
            Place::Offset { base, k } => {
                format!(".offset {} {}", paren(&self.place(base)), self.arg(k))
            }
            Place::Entry { base, key } => {
                format!(".entry {} {}", paren(&self.place(base)), self.arg(key))
            }
            Place::Elem { base, index, slots } => {
                format!(".elem {} {} {slots}", paren(&self.place(base)), self.arg(index))
            }
            Place::PackedElem { base, index, per_slot } => {
                format!(".packedElem {} {} {per_slot}", paren(&self.place(base)), self.arg(index))
            }
        }
    }
}

/// A term.
pub(crate) fn term(t: &Term) -> String {
    Printer::default().term(t)
}

/// Lean list items, one per line (`[]` for none).
fn block(items: &[String]) -> String {
    if items.is_empty() { "[]".into() } else { format!("[\n    {}]", items.join(",\n    ")) }
}

/// Terms as a Lean list, one per line (`[]` for none).
fn list(ts: &[Term]) -> String {
    if ts.is_empty() {
        "[]".to_string()
    } else {
        let ts: Vec<String> = ts.iter().map(|t| paren(&term(t))).collect();
        format!("[\n        {}]", ts.join(",\n        "))
    }
}

fn tys(ts: &[Ty]) -> String {
    ts.iter().map(ty).collect::<Vec<_>>().join(", ")
}

/// Each spec function as a Lean `SpecFn` record.
fn spec_fns(fns: &[SpecFn]) -> Vec<String> {
    fns.iter()
        .map(|f| {
            let ps: Vec<String> =
                f.params.iter().map(|(n, t)| format!("({}, {})", q(n), ty(t))).collect();
            format!(
                "{{ name := {},\n      params := [{}],\n      ret := {},\n      body := {},\n      isOpaque := {} }}",
                q(&f.name),
                ps.join(", "),
                ty(&f.ret),
                term(&f.body),
                f.is_opaque
            )
        })
        .collect()
}

/// A Lean `FnSpec` record. `ghostSets` is written only when it is not its default `[]`, which
/// solar-verify's export leaves it at (the ghost sets are `C_ghostSets`).
fn fn_spec(s: &FnSpec) -> String {
    let ghost_sets = if s.ghost_sets.is_empty() {
        String::new()
    } else {
        let sets: Vec<String> = s.ghost_sets.iter().map(ghost_set).collect();
        format!(",\n      ghostSets := [{}]", sets.join(", "))
    };
    format!(
        "{{ name := {},\n      selector := 0x{:08x},\n      params := [{}],\n      rets := [{}],\n      payable := {},\n      requires := {},\n      ensures := {},\n      succeedsIf := {}{ghost_sets} }}",
        q(&s.name),
        s.selector,
        tys(&s.params),
        tys(&s.rets),
        s.payable,
        list(&s.requires),
        list(&s.ensures),
        list(&s.succeeds_if)
    )
}

/// A bundle's `ctor` field, written only when it is not its default `none`, which solar-verify's
/// export leaves it at (the constructor's spec is `C_ctor`).
fn ctor_field(ctor: Option<&CtorSpec>) -> String {
    let Some(c) = ctor else { return String::new() };
    format!(
        ",\n    ctor := some\n    {{ params := [{}],\n      requires := {},\n      ensures := {} }}",
        tys(&c.params),
        list(&c.requires),
        list(&c.ensures)
    )
}

/// One ghost update `(g, [keys], e)`.
fn ghost_set((g, (keys, e)): &GhostSet) -> String {
    let ks: Vec<String> = keys.iter().map(|k| paren(&term(k))).collect();
    format!("({}, [{}], {})", q(g), ks.join(", "), paren(&term(e)))
}

/// The Lean module of `doc`, in namespace `module`, with what each contract's module shows
/// beyond the document (`lean_only`, by position; the default for a contract it lacks).
pub(crate) fn module(doc: &SpecExport, module: &str, lean_only: &[LeanOnly]) -> String {
    let m = &doc.manifest;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "import Verify.Spec.Contract\n\n/-!\nSpecs of {}, exported by solar-verify {} with `--emit-lean-spec`.\nGenerated: do not edit.\n-/\n\nnamespace {}\n\nopen SolidCore.Spec\n",
        doc_source(&m.source),
        env!("CARGO_PKG_VERSION"),
        module
    );
    let options: Vec<String> = m.options.iter().map(|o| q(o)).collect();
    let _ = writeln!(
        out,
        "/-- What the specs were exported from and are about. -/\ndef manifest : Manifest :=\n  {{ source := {},\n    sourceSha256 := {},\n    compiler := {},\n    options := [{}],\n    bytecodeSha256 := {} }}\n",
        q(&m.source),
        q(&m.source_sha256.to_string()),
        q(&m.compiler),
        options.join(", "),
        q(&m.bytecode_sha256)
    );
    // A file that imports others was read from a closure: the module states it as the document
    // does (every file with its SHA-256, the remappings in order, the digest). A one-file export
    // states none, and its module is as before.
    // Paths are any text a file system allows: written as Lean string literals (q), the
    // characters as they are and only quotes, backslashes and control characters escaped.
    if let Some(cl) = &doc.closure {
        let mut sources: Vec<_> = cl.sources.iter().collect();
        sources.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        let sources: Vec<String> = sources
            .iter()
            .map(|s| format!("({}, {})", q(&s.path), q(&s.sha256.to_string())))
            .collect();
        let remappings: Vec<String> = cl
            .remappings
            .iter()
            .map(|r| format!("({}, {}, {})", q(&r.context), q(&r.prefix), q(&r.path)))
            .collect();
        let _ = writeln!(
            out,
            "/-- The import closure the specs were read from: `manifest::closure_sha256` of\n`closureSources` and `closureRemappings`. -/\ndef closureSha256 : String := {}\n\n/-- Every file of the closure with its SHA-256, by path. -/\ndef closureSources : List (String × String) := [{}]\n\n/-- The import remappings, in order: context, prefix, path. -/\ndef closureRemappings : List (String × String × String) := [{}]\n",
            q(&cl.source_closure_sha256.to_string()),
            sources.join(", "),
            remappings.join(", ")
        );
    }
    for (i, c) in doc.contracts.iter().enumerate() {
        let none = LeanOnly::default();
        contract(&mut out, c, lean_only.get(i).unwrap_or(&none));
    }
    let trusted: Vec<String> = doc.trusted.iter().map(|t| q(t)).collect();
    let _ = writeln!(
        out,
        "/-- Trusted-base items these specs' proofs rely on beyond the verdict\n(`SolidCore.Spec.Assumptions`). -/\ndef trusted : List String := [{}]\n\nend {}",
        trusted.join(", "),
        module
    );
    out
}

fn contract(out: &mut String, c: &solar_certify_schema::spec::ContractExport, extra: &LeanOnly) {
    let spec = &c.bundle.spec;
    let name = &c.name;
    let invs: Vec<String> = spec
        .invariants
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let fields = extra.fields.iter().find(|f| f.0 == i).map_or(&[][..], |f| &f.1[..]);
            paren(&Printer { fields }.term(t))
        })
        .collect();
    let ghosts: Vec<String> = spec.ghosts.iter().map(|g| q(g)).collect();
    let specs: Vec<String> = spec.specs.iter().map(fn_spec).collect();
    let _ = writeln!(
        out,
        "/-- The specs of `{name}`. -/\ndef {name} : Bundle where\n  fuel := {}\n  spec :=\n  {{ name := {},\n    fns := [\n    {}],\n    invariants := [\n    {}],\n    ghosts := [{}],\n    specs := [\n    {}]{} }}\n\n/-- Every spec function call resolves and nests within the fuel. -/\ntheorem {name}_wf : {name}.WF = true := by decide +kernel\n",
        c.bundle.fuel,
        q(&spec.name),
        spec_fns(&spec.fns).join(",\n    "),
        invs.join(",\n    "),
        ghosts.join(", "),
        specs.join(",\n    "),
        ctor_field(spec.ctor.as_ref()),
    );
    if let Some(ctor) = &c.ctor_export {
        let _ = writeln!(
            out,
            "/-- `{name}`'s constructor spec: the spec functions it calls and their fuel, its parameters'\nABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),\nthe deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a\npre-state (`old` is refused). -/\ndef {name}_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=\n  ([{}], {}, [{}], {}, {}, {})\n",
            spec_fns(&ctor.fns).join(",\n    "),
            ctor.fuel,
            tys(&ctor.params),
            list(&ctor.requires),
            list(&ctor.ensures),
            list(&ctor.succeeds_if),
        );
    } else if let Some(why) = &c.ctor_refused {
        let _ = writeln!(
            out,
            "/-- Why `{name}`'s constructor spec is not exported. -/\ndef {name}_ctorRefused : String := {}\n",
            q(why),
        );
    }
    if spec.ghosts.is_empty() {
        return;
    }
    let sets: Vec<String> = c
        .ghost_sets
        .iter()
        .map(|(name, (selector, sets))| {
            let sets: Vec<String> = sets.iter().map(ghost_set).collect();
            format!("({}, 0x{selector:08x}, [{}])", q(name), sets.join(",\n        "))
        })
        .collect();
    let refused: Vec<String> =
        c.ghost_refused.iter().map(|(sig, why)| format!("({}, {})", q(sig), q(why))).collect();
    let _ = writeln!(
        out,
        "/-- The complete ghost transition of each of `{name}`'s exported functions, by name and\nselector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,\nwhich reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost\nstate the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A\nfunction listed with none leaves the ghost state as it was. -/\ndef {name}_ghostSets : List (String × Nat × List (String × List Term × Term)) := {}\n\n/-- The functions (by signature) whose ghost transition is not stated, with why. -/\ndef {name}_ghostRefused : List (String × String) := {}\n",
        block(&sets),
        block(&refused),
    );
    if c.ctor_ghost_sets_declared {
        let sets: Vec<String> = c.ctor_ghost_sets.iter().map(ghost_set).collect();
        let _ = writeln!(
            out,
            "/-- The constructor's ghost transition, from `Ghost.zero`, as `{name}_ghostSets`'s. -/\ndef {name}_ctorGhostSets : List (String × List Term × Term) := {}\n",
            block(&sets),
        );
    }
}

/// Whether `name` is a namespace `module` can open and close as written: at least two
/// dot-separated components, each an ASCII identifier (`[A-Za-z_][A-Za-z0-9_]*`). Lean reads such
/// a name as one identifier, keyword components included (no keyword has a dot), and does not read
/// one with a character outside its identifier characters, such as a combining accent.
pub(crate) fn is_namespace(name: &str) -> bool {
    let ident = |c: &str| {
        let mut chars = c.chars();
        chars.next().is_some_and(|h| h.is_ascii_alphabetic() || h == '_')
            && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    name.split('.').count() >= 2 && name.split('.').all(ident)
}
