//! The Lean text of a spec export: renders solar-verify's `spec_export` document
//! ([`SpecExport`]) as the Lean module `--emit-lean-spec` writes, over solidity-lean's
//! `SolidCore.Spec`.
//!
//! `--emit-lean-spec` builds the specs as the schema's typed tree (`spec_lean`), writes that
//! tree as JSON, reads the JSON back and renders this text from what it read, so the module and
//! `--emit-spec-json`'s document say the same thing. A few things the module shows are not
//! fields of the document; [`LeanOnly`] holds them (see `crates/verify/LEAN.md`).
//!
//! This file depends on the schema and the standard library only: the tests include it to render
//! a document they read.

use solar_certify_schema::spec::{
    BinOp, ContractExport, EnvVar, FnSpec, GhostSet, Place, SpecExport, SpecFn, Term, Ty, UnOp,
};
use std::fmt::Write;

/// The constructor's spec as the module shows it beyond the document's `CtorSpec`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CtorLean {
    /// The spec functions the constructor's spec calls (its own, never the bundle's).
    pub fns: Vec<SpecFn>,
    /// Their fuel.
    pub fuel: u32,
    /// Its succeeds-if conditions.
    pub succeeds_if: Vec<Term>,
}

/// What a contract's module shows that its [`ContractExport`] does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeanOnly {
    /// The constructor's spec functions, fuel and succeeds-if, when it has a spec.
    pub ctor: CtorLean,
    /// Whether the module states the constructor's ghost transition (`C_ctorGhostSets`), which
    /// it does for a constructor with a body whose ghost updates are exported, even with none.
    pub ctor_ghost: bool,
    /// For each invariant (by position), the field reads a struct invariant's field names stand
    /// for: the module writes each in one more pair of parentheses.
    pub fields: Vec<(usize, Vec<Term>)>,
}

impl LeanOnly {
    /// What a document alone says of a contract: no constructor spec functions or succeeds-if,
    /// a constructor ghost transition only when it sets a ghost, and no struct invariant fields.
    pub(crate) fn of(c: &ContractExport) -> Self {
        Self { ctor_ghost: !c.ctor_ghost_sets.is_empty(), ..Self::default() }
    }
}

/// The 4-byte selector of a signature.
pub(crate) fn selector(sig: &str) -> u32 {
    let h = alloy_primitives::keccak256(sig.as_bytes());
    u32::from_be_bytes([h[0], h[1], h[2], h[3]])
}

/// A Lean string literal.
pub(crate) fn q(s: &str) -> String {
    format!("{s:?}")
}

fn paren(s: &str) -> String {
    format!("({s})")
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

fn fn_spec(s: &FnSpec) -> String {
    format!(
        "{{ name := {},\n      selector := 0x{:08x},\n      params := [{}],\n      rets := [{}],\n      payable := {},\n      requires := {},\n      ensures := {},\n      succeedsIf := {} }}",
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

/// One ghost update `(g, [keys], e)`.
fn ghost_set((g, (keys, e)): &GhostSet) -> String {
    let ks: Vec<String> = keys.iter().map(|k| paren(&term(k))).collect();
    format!("({}, [{}], {})", q(g), ks.join(", "), paren(&term(e)))
}

/// The Lean module of `doc`, in namespace `module`, with what each contract's module shows
/// beyond the document (`lean_only`, by position; [`LeanOnly::of`] for a contract it lacks).
pub(crate) fn module(doc: &SpecExport, module: &str, lean_only: &[LeanOnly]) -> String {
    let m = &doc.manifest;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "import Verify.Spec.Contract\n\n/-!\nSpecs of `{}`, exported by solar-verify {} with `--emit-lean-spec`.\nGenerated: do not edit.\n-/\n\nnamespace {}\n\nopen SolidCore.Spec\n",
        m.source,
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
    for (i, c) in doc.contracts.iter().enumerate() {
        let derived;
        let extra = match lean_only.get(i) {
            Some(e) => e,
            None => {
                derived = LeanOnly::of(c);
                &derived
            }
        };
        contract(&mut out, c, extra);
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

fn contract(out: &mut String, c: &ContractExport, extra: &LeanOnly) {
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
        "/-- The specs of `{name}`. -/\ndef {name} : Bundle where\n  fuel := {}\n  spec :=\n  {{ name := {},\n    fns := [\n    {}],\n    invariants := [\n    {}],\n    ghosts := [{}],\n    specs := [\n    {}] }}\n\n/-- Every spec function call resolves and nests within the fuel. -/\ntheorem {name}_wf : {name}.WF = true := by decide +kernel\n",
        c.bundle.fuel,
        q(&spec.name),
        spec_fns(&spec.fns).join(",\n    "),
        invs.join(",\n    "),
        ghosts.join(", "),
        specs.join(",\n    "),
    );
    if let Some(ctor) = &spec.ctor {
        let own = &extra.ctor;
        let _ = writeln!(
            out,
            "/-- `{name}`'s constructor spec: the spec functions it calls and their fuel, its parameters'\nABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),\nthe deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a\npre-state (`old` is refused). -/\ndef {name}_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=\n  ([{}], {}, [{}], {}, {}, {})\n",
            spec_fns(&own.fns).join(",\n    "),
            own.fuel,
            tys(&ctor.params),
            list(&ctor.requires),
            list(&ctor.ensures),
            list(&own.succeeds_if),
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
    // A function whose ghost transition is refused is listed in `ghost_refused` by signature
    // (`C.f(uint256)`), and not in the ghost sets.
    let refused: Vec<u32> = c
        .ghost_refused
        .iter()
        .filter_map(|(sig, _)| {
            let (_, f) = sig.split_once('.')?;
            f.contains('(').then(|| selector(f))
        })
        .collect();
    let sets: Vec<String> = spec
        .specs
        .iter()
        .filter(|s| !refused.contains(&s.selector))
        .map(|s| {
            let sets: Vec<String> = s.ghost_sets.iter().map(ghost_set).collect();
            format!("({}, 0x{:08x}, [{}])", q(&s.name), s.selector, sets.join(",\n        "))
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
    if extra.ctor_ghost {
        let sets: Vec<String> = c.ctor_ghost_sets.iter().map(ghost_set).collect();
        let _ = writeln!(
            out,
            "/-- The constructor's ghost transition, from `Ghost.zero`, as `{name}_ghostSets`'s. -/\ndef {name}_ctorGhostSets : List (String × List Term × Term) := {}\n",
            block(&sets),
        );
    }
}
