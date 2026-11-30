//! Loop invariant candidates the driver infers (untrusted) and Lean re-checks: solidity-lean's
//! `WExpr` (`SolidCore/Refinement/Generic/Tree.lean`) and `F` (`Verify/LoopSource/Equiv/Inv.lean`),
//! constructor for constructor (since 1.7).

use crate::Int;
use serde::{Deserialize, Serialize};

/// `UnOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum UnOp {
    Iszero,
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
    Lt,
    Gt,
    Eq,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Byte,
}

/// `WExpr`: a word of the call.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum WExpr {
    Lit { n: Int },
    Arg { i: u32 },
    Init { slot: Int },
    Un { op: UnOp, a: Box<Self> },
    Bin { op: BinOp, a: Box<Self>, b: Box<Self> },
    Sinit { k: Box<Self> },
    Sel { c: Box<Self>, a: Box<Self>, b: Box<Self> },
    Hash { a: Box<Self>, b: Box<Self> },
    Caller,
}

/// `F`: a formula over words.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum F {
    Fact {
        e: WExpr,
        b: bool,
    },
    Le {
        a: WExpr,
        b: WExpr,
    },
    Lt {
        a: WExpr,
        b: WExpr,
    },
    Eq {
        a: WExpr,
        b: WExpr,
    },
    /// `a + d = b + c` as integers.
    Lin {
        a: WExpr,
        b: WExpr,
        c: WExpr,
        d: WExpr,
    },
    Or {
        f: Box<Self>,
        g: Box<Self>,
    },
    Not {
        f: Box<Self>,
    },
}

/// An invariant: its conjuncts and the measure that decreases each iteration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Invariant {
    /// The conjuncts.
    pub conjuncts: Vec<F>,
    /// The measure.
    pub measure: WExpr,
}

/// Where a candidate comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum CandidateSource {
    /// The loop's `@custom:invariant` annotations.
    Annotation,
    /// The driver's untrusted inference.
    Inferred,
}

/// One loop function's invariant candidates (`GenWhile.emit`'s source and target invariants,
/// or `GenInfer.emit`'s one), which only the kernel's checks make a reason to pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopCandidate {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector.
    pub selector: u32,
    /// Where the candidates come from.
    pub source: CandidateSource,
    /// The invariant over the source loop, for the while route.
    pub source_invariant: Option<Invariant>,
    /// The invariant over the MIR loop.
    pub invariant: Invariant,
}
