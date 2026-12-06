//! Loop invariant candidates the driver infers (untrusted) and Lean re-checks: solidity-lean's
//! `WExpr` (`SolidCore/Refinement/Generic/Tree.lean`) and `F` (`Verify/LoopSource/Equiv/Inv.lean`),
//! constructor for constructor.

use crate::{
    Int,
    interface::Interface,
    source::{SourceFacts, SourceLoop, check_loop_ref},
};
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
    Mod,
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
    /// The loop the candidates are about, by its index in the contract's `source_facts.loops`
    /// (all its loops, not only the function's), as a route's `loop` names it; that loop is in
    /// `function` ([`LoopCandidate::check_loop`]).
    pub r#loop: u32,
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
    /// The exit condition's words.
    pub exits: Vec<WExpr>,
    pub steps: Vec<WExpr>,
    pub inits: Vec<WExpr>,
}

/// A loop function's cut-point leaves, which Lean computes (`GenInfer.exportLeaves`,
/// `GenWhile`'s probe) for the driver's invariant inference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopLeaves {
    /// The function (`Contract.f`), when known.
    pub function: Option<String>,
    /// The loop whose cut-point leaves these are, by its index in the contract's
    /// `source_facts.loops` (all its loops, not only the function's), as a route's `loop` names
    /// it; that loop is in `function`, when given ([`LoopLeaves::check_loop`]).
    pub r#loop: u32,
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

impl WExpr {
    /// Whether `op` occurs in the word.
    pub fn uses(&self, op: BinOp) -> bool {
        match self {
            Self::Lit { .. } | Self::Arg { .. } | Self::Init { .. } | Self::Caller => false,
            Self::Un { a, .. } | Self::Sinit { k: a } => a.uses(op),
            Self::Bin { op: o, a, b } => *o == op || a.uses(op) || b.uses(op),
            Self::Hash { a, b } => a.uses(op) || b.uses(op),
            Self::Sel { c, a, b } => c.uses(op) || a.uses(op) || b.uses(op),
        }
    }
}

impl F {
    /// Whether `op` occurs in one of the formula's words.
    pub fn uses(&self, op: BinOp) -> bool {
        match self {
            Self::Fact { e, .. } => e.uses(op),
            Self::Le { a, b } | Self::Lt { a, b } | Self::Eq { a, b } => a.uses(op) || b.uses(op),
            Self::Lin { a, b, c, d } => [a, b, c, d].iter().any(|w| w.uses(op)),
            Self::Or { f, g } => f.uses(op) || g.uses(op),
            Self::Not { f } => f.uses(op),
        }
    }
}

impl Invariant {
    /// Whether `op` occurs in a conjunct or the measure.
    pub fn uses(&self, op: BinOp) -> bool {
        self.conjuncts.iter().any(|f| f.uses(op)) || self.measure.uses(op)
    }
}

impl Tree {
    /// Whether `op` occurs in one of the outcomes' words.
    pub fn uses(&self, op: BinOp) -> bool {
        match self {
            Self::Halt { out, writes, .. } => {
                out.iter().any(|b| matches!(b, OByte::ByteOf { e, .. } if e.uses(op)))
                    || writes.iter().any(|(k, v)| k.uses(op) || v.uses(op))
            }
            Self::Ite { c, t, e } => c.uses(op) || t.uses(op) || e.uses(op),
        }
    }
}

impl Leaf {
    /// Whether `op` occurs in the leaf's facts or where it goes.
    pub fn uses(&self, op: BinOp) -> bool {
        self.facts.iter().any(|f| f.e.uses(op))
            || match &self.out {
                Out::Exit { tree } => tree.uses(op),
                Out::Back { words } => words.iter().any(|w| w.uses(op)),
            }
    }
}

impl LoopCandidate {
    /// Whether `op` occurs in one of the invariants.
    pub fn uses(&self, op: BinOp) -> bool {
        self.source_invariant.as_ref().is_some_and(|i| i.uses(op)) || self.invariant.uses(op)
    }

    /// The loop the candidates are about, in their contract's source facts and interface:
    /// refused when `loop` is not one of its loops, or one outside `function` or its `selector`.
    pub fn check_loop<'a>(
        &self,
        facts: &'a SourceFacts,
        iface: &Interface,
    ) -> Result<&'a SourceLoop, String> {
        check_loop_ref(facts, iface, Some(&self.function), Some(self.selector), self.r#loop)
    }
}

impl LoopLeaves {
    /// Whether `op` occurs in one of the document's words.
    pub fn uses(&self, op: BinOp) -> bool {
        let words = |ws: &[WExpr]| ws.iter().any(|w| w.uses(op));
        self.cases.iter().flatten().any(|f| f.e.uses(op))
            || self.entry.iter().chain(&self.iteration).any(|l| l.uses(op))
            || self.tree.as_ref().is_some_and(|t| t.uses(op))
            || self
                .header
                .as_ref()
                .is_some_and(|h| words(&h.exits) || words(&h.steps) || words(&h.inits))
    }

    /// The loop whose leaves these are, in their contract's source facts and interface: refused
    /// when `loop` is not one of its loops, one outside `selector`'s function, or one outside
    /// `function` when that is given.
    pub fn check_loop<'a>(
        &self,
        facts: &'a SourceFacts,
        iface: &Interface,
    ) -> Result<&'a SourceLoop, String> {
        check_loop_ref(facts, iface, self.function.as_deref(), Some(self.selector), self.r#loop)
    }
}

/// The shapes of `loop_leaves` and `loop_candidate` at versions 2.0 and 2.1, which name no loop:
/// only the contract's source facts and the function's routes can tell which loop one is about,
/// so a document of these shapes is refused rather than read as the current version.
pub mod v2_1 {
    use super::{CandidateSource, Fact, Invariant, Leaf, Tree, WhileHeader};
    use serde::{Deserialize, Serialize};

    /// `LoopCandidate` at 2.1: without `loop`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct LoopCandidate {
        pub function: String,
        pub selector: u32,
        pub source: CandidateSource,
        pub source_invariant: Option<Invariant>,
        pub invariant: Invariant,
    }

    /// `LoopLeaves` at 2.1: without `loop`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct LoopLeaves {
        pub function: Option<String>,
        pub selector: u32,
        pub nargs: u32,
        pub nhw: u32,
        pub cases: Vec<Vec<Fact>>,
        pub entry: Vec<Leaf>,
        pub iteration: Vec<Leaf>,
        pub tree: Option<Tree>,
        pub tree_source: Option<String>,
        pub header: Option<WhileHeader>,
    }

    impl LoopCandidate {
        /// The candidates at the current version, about `loop` (an index in the contract's
        /// `source_facts.loops`), which the caller must know from elsewhere.
        pub fn about(self, r#loop: u32) -> super::LoopCandidate {
            let Self { function, selector, source, source_invariant, invariant } = self;
            super::LoopCandidate { function, r#loop, selector, source, source_invariant, invariant }
        }
    }

    impl LoopLeaves {
        /// The leaves at the current version, of `loop` (an index in the contract's
        /// `source_facts.loops`), which the caller must know from elsewhere.
        pub fn about(self, r#loop: u32) -> super::LoopLeaves {
            let Self {
                function,
                selector,
                nargs,
                nhw,
                cases,
                entry,
                iteration,
                tree,
                tree_source,
                header,
            } = self;
            super::LoopLeaves {
                function,
                r#loop,
                selector,
                nargs,
                nhw,
                cases,
                entry,
                iteration,
                tree,
                tree_source,
                header,
            }
        }
    }
}
