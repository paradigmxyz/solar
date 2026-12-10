//! solar-verify's export of a source's specifications, mirroring solidity-lean's
//! `SolidCore.Spec` (`Verify/Spec/Syntax.lean`, `Verify/Spec/Contract.lean`) constructor for
//! constructor, with the facts the driver needs about each function beside it.
//!
//! A [`ContractExport`]'s `bundle` is the Lean module's `def C : Bundle` exactly; what the
//! module states in its own constants (`C_ghostSets`, `C_ctor`, `C_ctorGhostSets`...) is in
//! the export's other fields. [`v2_0`] reads the shape of version 2.0, and [`v2_3`] that of
//! versions 2.1 to 2.3, which name no closure.

use crate::{Int, Sha256};
use serde::{Deserialize, Serialize};

/// `Ty`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum Ty {
    Uint { bits: u16 },
    Int { bits: u16 },
    Bool,
    Address,
    FixedBytes { n: u8 },
    Enum { count: u16 },
    Math,
}

/// `EnvVar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum EnvVar {
    Sender,
    Value,
    Timestamp,
    #[serde(rename = "self")]
    SelfAddress,
    Time,
}

/// `UnOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum UnOp {
    Neg,
    Not,
}

/// `BinOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Band,
    Bor,
    Bxor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Implies,
}

/// `Term`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum Term {
    Lit { v: Int },
    Arg { i: u32 },
    Ret { i: u32 },
    Var { name: String },
    Env { v: EnvVar },
    Load { place: Place, offset: Box<Self>, size: u32, ty: Ty },
    Len { place: Place },
    Ghost { name: String, keys: Vec<Self> },
    Old { e: Box<Self> },
    Un { op: UnOp, e: Box<Self> },
    Bin { op: BinOp, a: Box<Self>, b: Box<Self> },
    Shl { e: Box<Self>, k: u32 },
    Shr { e: Box<Self>, k: u32 },
    Ite { c: Box<Self>, a: Box<Self>, b: Box<Self> },
    All { x: String, ty: Ty, body: Box<Self> },
    Ex { x: String, ty: Ty, body: Box<Self> },
    Call { r#fn: String, args: Vec<Self> },
}

/// `Place`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum Place {
    Slot {
        n: Int,
    },
    Offset {
        base: Box<Self>,
        k: Box<Term>,
    },
    Entry {
        base: Box<Self>,
        key: Box<Term>,
    },
    Elem {
        base: Box<Self>,
        index: Box<Term>,
        slots: u32,
    },
    PackedElem {
        base: Box<Self>,
        index: Box<Term>,
        #[serde(rename = "perSlot")]
        per_slot: u32,
    },
}

/// `SpecFn`: a pure or view function specs may call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpecFn {
    pub name: String,
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub body: Term,
    pub is_opaque: bool,
}

/// One ghost assignment: the ghost, then its keys and its new value. Lean's
/// `String × List Term × Term` is `String × (List Term × Term)`, so it is written
/// `[ghost, [keys, value]]`.
pub type GhostSet = (String, (Vec<Term>, Term));

/// One function's complete ghost transition: its name, its selector and its ghost assignments in
/// program order. Lean's `String × Nat × List (String × List Term × Term)` is
/// `String × (Nat × List ...)`, so it is written `[name, [selector, sets]]`.
pub type FnGhostSets = (String, (u32, Vec<GhostSet>));

/// `FnSpec`: one function's spec. solar-verify's export leaves `ghost_sets` empty, as the Lean
/// module's bundle does, and states each function's ghost transition in
/// [`ContractExport::ghost_sets`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub struct FnSpec {
    pub name: String,
    pub selector: u32,
    pub params: Vec<Ty>,
    pub rets: Vec<Ty>,
    pub payable: bool,
    pub requires: Vec<Term>,
    pub ensures: Vec<Term>,
    pub succeeds_if: Vec<Term>,
    pub ghost_sets: Vec<GhostSet>,
}

/// `CtorSpec`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CtorSpec {
    pub params: Vec<Ty>,
    pub requires: Vec<Term>,
    pub ensures: Vec<Term>,
}

/// `ContractSpec`. solar-verify's export leaves `ctor` `None`, as the Lean module's bundle does,
/// and states the constructor's spec in [`ContractExport::ctor_export`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ContractSpec {
    pub name: String,
    pub fns: Vec<SpecFn>,
    pub invariants: Vec<Term>,
    pub ghosts: Vec<String>,
    pub specs: Vec<FnSpec>,
    pub ctor: Option<CtorSpec>,
}

/// `Bundle`: a contract's specs and the fuel spec functions unfold with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    /// `spec`.
    pub spec: ContractSpec,
    /// `fuel`.
    pub fuel: u32,
}

/// `Manifest`: what the specs were exported from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpecManifest {
    /// The source, as solar-verify was given it.
    pub source: String,
    /// Its SHA-256.
    pub source_sha256: Sha256,
    /// The compiler.
    pub compiler: String,
    /// solar-verify's options.
    pub options: Vec<String>,
    /// The runtime bytecode's SHA-256 the export was bound to, when given (else empty).
    pub bytecode_sha256: String,
}

/// The storage slots a function's spec terms hash keys into: the base slots of the mappings it
/// reads, flat (`m[k]`) and nested (`m[k1][k2]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MappingSlots {
    /// Slots of mappings read with one key.
    pub flat: Vec<Int>,
    /// Slots of mappings read with two keys.
    pub nested: Vec<Int>,
}

/// What the driver needs to know about one exported function's spec, which it would otherwise
/// read back from the terms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FnFacts {
    /// `FnSpec.name` (`Contract.function`).
    pub name: String,
    /// Its selector.
    pub selector: u32,
    /// The mapping slots its requires, ensures and succeeds-if conditions read.
    pub slots: MappingSlots,
    /// Whether a succeeds-if condition of a non-payable function has the conjunct
    /// `msg.value == 0`.
    pub succeeds_if_nonpayable: bool,
    /// The environment its spec reads (`sender`, `value`, `timestamp`...).
    pub env: Vec<EnvVar>,
    /// Every mapping read of those conditions whose base is neither a literal slot nor a mapping
    /// of one (a mapping in a struct or an array), in words. Their slots are not in `slots`: a
    /// consumer that needs every mapping slot refuses a function that lists one.
    pub unclassified: Vec<String>,
}

/// One contract's export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ContractExport {
    /// The Lean name of its bundle.
    pub name: String,
    /// The bundle, as the Lean module's `def C : Bundle` states it.
    pub bundle: Bundle,
    /// Facts about each spec, in `bundle.spec.specs`' order.
    pub facts: Vec<FnFacts>,
    /// Why the constructor's spec is not exported, if it is not.
    pub ctor_refused: Option<String>,
    /// Functions whose ghost updates are not exported, and why.
    pub ghost_refused: Vec<(String, String)>,
    /// The ghost transition of each function `ghost_refused` does not name, in
    /// `bundle.spec.specs`' order, when the contract has ghosts (the Lean module's
    /// `C_ghostSets`).
    pub ghost_sets: Vec<FnGhostSets>,
    /// The constructor's ghost assignments.
    pub ctor_ghost_sets: Vec<GhostSet>,
    /// Whether the export declares the constructor's ghost assignments at all, which an empty
    /// `ctor_ghost_sets` cannot tell.
    pub ctor_ghost_sets_declared: bool,
    /// The constructor's export, when it has a spec.
    pub ctor_export: Option<CtorExport>,
}

/// The constructor's export: the spec functions its spec calls with their fuel, and its
/// parameters, requires, ensures and succeeds-if conditions (the Lean module's `C_ctor`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CtorExport {
    /// The spec functions its spec calls.
    pub fns: Vec<SpecFn>,
    /// The fuel they unfold with.
    pub fuel: u32,
    /// Its parameters.
    pub params: Vec<Ty>,
    /// Its requires conditions.
    pub requires: Vec<Term>,
    /// Its ensures conditions.
    pub ensures: Vec<Term>,
    /// Its succeeds-if conditions.
    pub succeeds_if: Vec<Term>,
}

/// solar-verify's export of a source's specifications (`--emit-spec-json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpecExport {
    /// What was exported.
    pub manifest: SpecManifest,
    /// Each contract's bundle.
    pub contracts: Vec<ContractExport>,
    /// What the export trusts, in words.
    pub trusted: Vec<String>,
    /// The import closure the export read, when it read one; `null` for an export of one file.
    pub closure: Option<SpecClosure>,
}

/// The files an export read and the remappings it resolved imports with, with the stage
/// manifest's encoding (its `sources`, `remappings` and `source_closure_sha256`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpecClosure {
    /// Every file it read, with its SHA-256.
    pub sources: Vec<crate::manifest::SourceFile>,
    /// The remappings, in order.
    pub remappings: Vec<crate::manifest::Remapping>,
    /// [`crate::manifest::closure_sha256`] of `sources` and `remappings`.
    pub source_closure_sha256: Sha256,
}

impl SpecClosure {
    /// Checks what the closure states, and returns every way it does not hold: a path listed
    /// twice, and a digest other than [`crate::manifest::closure_sha256`] of its sources and
    /// remappings.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        let mut paths = std::collections::BTreeSet::new();
        for s in &self.sources {
            if !paths.insert(s.path.as_str()) {
                errors.push(format!("source {} is listed twice", s.path));
            }
        }
        // NOTE: a path listed twice has no digest, and is refused above already.
        if let Ok(digest) = crate::manifest::closure_sha256(&self.sources, &self.remappings)
            && digest != self.source_closure_sha256
        {
            errors.push(format!(
                "source_closure_sha256 {} is not {digest}, the digest of its sources and remappings",
                self.source_closure_sha256
            ));
        }
        if errors.is_empty() { Ok(()) } else { Err(errors) }
    }
}

/// The `spec_export` shape of versions 2.1 to 2.3, which names no closure, and its reading as
/// the current one: an export of one file.
pub mod v2_3 {
    use super::{ContractExport, SpecManifest};
    use serde::{Deserialize, Serialize};

    /// `SpecExport` at 2.3: without `closure`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct SpecExport {
        pub manifest: SpecManifest,
        pub contracts: Vec<ContractExport>,
        pub trusted: Vec<String>,
    }

    /// The export as the current version states it, without a closure.
    pub fn upgrade(old: SpecExport) -> super::SpecExport {
        let SpecExport { manifest, contracts, trusted } = old;
        super::SpecExport { manifest, contracts, trusted, closure: None }
    }
}

/// The `spec_export` shape of version 2.0, and its reading as the current one.
///
/// At 2.0 the bundle held each function's ghost assignments (`FnSpec.ghost_sets`) and the
/// constructor's spec (`ContractSpec.ctor`), which the Lean module's `def C : Bundle` leaves at
/// their defaults and states in `C_ghostSets` and `C_ctor`; and the facts had no
/// `unclassified`. [`v2_0::upgrade`] moves each function's ghost assignments to
/// [`ContractExport::ghost_sets`] as the Lean module lists them, drops a constructor spec that
/// `ctor_export` holds, and refuses what it cannot carry over faithfully.
pub mod v2_0 {
    use super::{
        Bundle, CtorExport, CtorSpec, EnvVar, FnSpec, GhostSet, MappingSlots, Place, SpecFn,
        SpecManifest, Term,
    };
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeSet;

    /// `FnFacts` at 2.0: without `unclassified`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct FnFacts {
        pub name: String,
        pub selector: u32,
        pub slots: MappingSlots,
        pub succeeds_if_nonpayable: bool,
        pub env: Vec<EnvVar>,
    }

    /// `ContractExport` at 2.0: without `ghost_sets`, which the bundle's `FnSpec`s held.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct ContractExport {
        pub name: String,
        pub bundle: Bundle,
        pub facts: Vec<FnFacts>,
        pub ctor_refused: Option<String>,
        pub ghost_refused: Vec<(String, String)>,
        pub ctor_ghost_sets: Vec<GhostSet>,
        pub ctor_ghost_sets_declared: bool,
        pub ctor_export: Option<CtorExport>,
    }

    /// `SpecExport` at 2.0.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct SpecExport {
        pub manifest: SpecManifest,
        pub contracts: Vec<ContractExport>,
        pub trusted: Vec<String>,
    }

    /// `export` as the current version states it, or why it cannot be:
    ///
    /// - each function's ghost assignments move to `ghost_sets` with its name and selector, for
    ///   every function `ghost_refused` does not name, when the contract has ghosts, as the Lean
    ///   module's `C_ghostSets` listed them; a function `ghost_refused` names, or one of a contract
    ///   without ghosts, that has ghost assignments is refused;
    /// - a constructor spec that is `ctor_export`'s parameters, requires and ensures is dropped
    ///   from the bundle; one that differs from `ctor_export` is refused, and one without a
    ///   `ctor_export` stays;
    /// - `unclassified` is empty, and a function whose conditions read a mapping whose base is
    ///   neither a literal slot nor a mapping of one, which 2.0's facts did not report, is refused.
    pub fn upgrade(export: SpecExport) -> Result<super::SpecExport, String> {
        let SpecExport { manifest, contracts, trusted } = export;
        let contracts = contracts.into_iter().map(contract).collect::<Result<_, _>>()?;
        Ok(super::SpecExport { manifest, contracts, trusted, closure: None })
    }

    fn contract(c: ContractExport) -> Result<super::ContractExport, String> {
        let ContractExport {
            name,
            mut bundle,
            facts,
            ctor_refused,
            ghost_refused,
            ctor_ghost_sets,
            ctor_ghost_sets_declared,
            ctor_export,
        } = c;
        // A function `ghost_refused` names by signature (`C.f(uint256)`); `C.constructor` is the
        // constructor.
        let refused: Vec<u32> = ghost_refused
            .iter()
            .filter_map(|(sig, _)| {
                let (_, f) = sig.split_once('.')?;
                f.contains('(').then(|| selector(f))
            })
            .collect();
        let spec = &mut bundle.spec;
        let mut ghost_sets = vec![];
        for s in &mut spec.specs {
            let sets = std::mem::take(&mut s.ghost_sets);
            if refused.contains(&s.selector) || spec.ghosts.is_empty() {
                if !sets.is_empty() {
                    return Err(format!(
                        "{}: {} has ghost assignments the Lean module does not state",
                        name, s.name
                    ));
                }
                continue;
            }
            ghost_sets.push((s.name.clone(), (s.selector, sets)));
        }
        match (spec.ctor.take(), &ctor_export) {
            (Some(ctor), Some(e)) => {
                let held = CtorSpec {
                    params: e.params.clone(),
                    requires: e.requires.clone(),
                    ensures: e.ensures.clone(),
                };
                if ctor != held {
                    return Err(format!(
                        "{name}: the bundle's constructor spec is not `ctor_export`'s"
                    ));
                }
            }
            (ctor, _) => spec.ctor = ctor,
        }
        for s in &spec.specs {
            if let Some(base) = unclassified(s, &spec.fns) {
                return Err(format!(
                    "{name}: {} reads a mapping held in {base}, which version 2.0's facts do \
                     not report; export it again",
                    s.name
                ));
            }
        }
        let facts = facts
            .into_iter()
            .map(|f| super::FnFacts {
                name: f.name,
                selector: f.selector,
                slots: f.slots,
                succeeds_if_nonpayable: f.succeeds_if_nonpayable,
                env: f.env,
                unclassified: vec![],
            })
            .collect();
        Ok(super::ContractExport {
            name,
            bundle,
            facts,
            ctor_refused,
            ghost_refused,
            ghost_sets,
            ctor_ghost_sets,
            ctor_ghost_sets_declared,
            ctor_export,
        })
    }

    /// The 4-byte selector of a signature.
    fn selector(sig: &str) -> u32 {
        let h = alloy_primitives::keccak256(sig.as_bytes());
        u32::from_be_bytes([h[0], h[1], h[2], h[3]])
    }

    /// The base of a mapping read of `spec`'s conditions (or of the spec functions of `fns` they
    /// call) that is neither a literal slot nor a mapping of one, if there is one, in words.
    fn unclassified(spec: &FnSpec, fns: &[SpecFn]) -> Option<&'static str> {
        let mut todo: Vec<&Term> =
            spec.requires.iter().chain(&spec.ensures).chain(&spec.succeeds_if).collect();
        let mut seen = BTreeSet::new();
        while let Some(t) = todo.pop() {
            let mut found = None;
            term(
                t,
                &mut |p| {
                    if let Place::Entry { base, .. } = p
                        && !matches!(&**base, Place::Slot { .. })
                        && !matches!(&**base, Place::Entry { base, .. } if matches!(&**base, Place::Slot { .. }))
                    {
                        found.get_or_insert(match &**base {
                            Place::Offset { .. } => "a struct field",
                            Place::Elem { .. } | Place::PackedElem { .. } => "an array element",
                            _ => "a mapping entry deeper than a mapping of a literal slot",
                        });
                    }
                },
                &mut |f| {
                    if seen.insert(f) {
                        todo.extend(fns.iter().filter(|g| g.name == f).map(|g| &g.body));
                    }
                },
            );
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Visits every place of `t` with `place`, and names every spec function it calls to `call`.
    fn term<'t>(t: &'t Term, place: &mut impl FnMut(&'t Place), call: &mut impl FnMut(&'t str)) {
        match t {
            Term::Lit { .. }
            | Term::Arg { .. }
            | Term::Ret { .. }
            | Term::Var { .. }
            | Term::Env { .. } => {}
            Term::Load { place: p, offset, .. } => {
                places(p, place, call);
                term(offset, place, call);
            }
            Term::Len { place: p } => places(p, place, call),
            Term::Ghost { keys: ts, .. } => ts.iter().for_each(|t| term(t, place, call)),
            Term::Call { r#fn, args } => {
                call(r#fn);
                args.iter().for_each(|t| term(t, place, call));
            }
            Term::Old { e } | Term::Un { e, .. } | Term::Shl { e, .. } | Term::Shr { e, .. } => {
                term(e, place, call)
            }
            Term::All { body, .. } | Term::Ex { body, .. } => term(body, place, call),
            Term::Bin { a, b, .. } => {
                term(a, place, call);
                term(b, place, call);
            }
            Term::Ite { c, a, b } => {
                term(c, place, call);
                term(a, place, call);
                term(b, place, call);
            }
        }
    }

    fn places<'t>(p: &'t Place, place: &mut impl FnMut(&'t Place), call: &mut impl FnMut(&'t str)) {
        place(p);
        match p {
            Place::Slot { .. } => {}
            Place::Offset { base, k: t }
            | Place::Entry { base, key: t }
            | Place::Elem { base, index: t, .. }
            | Place::PackedElem { base, index: t, .. } => {
                places(base, place, call);
                term(t, place, call);
            }
        }
    }
}
