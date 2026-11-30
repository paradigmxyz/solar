//! solar-verify's export of a source's specifications, mirroring solidity-lean's
//! `SolidCore.Spec` (`Verify/Spec/Syntax.lean`, `Verify/Spec/Contract.lean`) constructor for
//! constructor, with the facts the driver needs about each function beside it.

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

/// `FnSpec`: one function's spec.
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

/// `ContractSpec`.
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
}

/// One contract's export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ContractExport {
    /// The Lean name of its bundle.
    pub name: String,
    /// The bundle.
    pub bundle: Bundle,
    /// Facts about each spec, in `bundle.spec.specs`' order.
    pub facts: Vec<FnFacts>,
    /// Why the constructor's spec is not exported, if it is not.
    pub ctor_refused: Option<String>,
    /// Functions whose ghost updates are not exported, and why.
    pub ghost_refused: Vec<(String, String)>,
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
}
