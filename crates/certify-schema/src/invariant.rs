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

/// `OByte`: an output byte.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum OByte {
    Lit { b: u8 },
    ByteOf { e: WExpr, i: u32 },
}

/// `Tree`: the outcomes after a loop exits.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Tree {
    /// A halt: whether it succeeds, its output bytes, its storage writes and its log count.
    Halt {
        /// Whether it succeeds.
        ok: bool,
        /// Its output.
        out: Vec<OByte>,
        /// Its writes, key and value.
        writes: Vec<(WExpr, WExpr)>,
        /// How many logs it emits.
        logs: u32,
    },
    /// A branch.
    Ite {
        /// The condition.
        c: WExpr,
        /// When it is not zero.
        t: Box<Self>,
        /// When it is zero.
        e: Box<Self>,
    },
}

/// A fact on a path: a word and whether it is not zero.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Fact {
    /// The word.
    pub e: WExpr,
    /// Whether it is not zero.
    pub b: bool,
}

/// `Out`: where a leaf goes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Out {
    /// Out of the loop, into these outcomes.
    Exit {
        /// The outcomes.
        tree: Tree,
    },
    /// Back to the header, with these words.
    Back {
        /// The header's words.
        words: Vec<WExpr>,
    },
}

/// One leaf of the cut-point check: its path facts and where it goes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    /// The facts on its path.
    pub facts: Vec<Fact>,
    /// Where it goes.
    pub out: Out,
}

/// The while route's header: its variables, parameters, exit condition, steps and initial values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WhileHeader {
    pub names: Vec<String>,
    pub params: Vec<String>,
    /// Deprecated since 1.12 and written `null`: see `exits`. A 1.10 or 1.11 document's one exit
    /// word.
    #[serde(default)]
    pub exit: Option<WExpr>,
    /// The exit condition's words (since 1.12).
    #[serde(default)]
    pub exits: Vec<WExpr>,
    pub steps: Vec<WExpr>,
    pub inits: Vec<WExpr>,
}

/// A loop function's cut-point leaves, which Lean computes (`GenInfer.exportLeaves`,
/// `GenWhile`'s probe) for the driver's invariant inference (since 1.10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopLeaves {
    /// The function (`Contract.f`), when known.
    pub function: Option<String>,
    /// Its selector.
    pub selector: u32,
    /// Its argument words.
    pub nargs: u32,
    /// The header's words.
    pub nhw: u32,
    /// The cut certificate's cases.
    pub cases: Vec<Vec<Fact>>,
    /// The leaves from the entry to the header.
    pub entry: Vec<Leaf>,
    /// The leaves of one iteration.
    pub iteration: Vec<Leaf>,
    /// The source's outcomes, when the route states them.
    pub tree: Option<Tree>,
    /// Where they come from (`erasure`, `while source`).
    pub tree_source: Option<String>,
    /// The while route's header.
    pub header: Option<WhileHeader>,
}
