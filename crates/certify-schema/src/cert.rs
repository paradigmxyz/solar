//! Untrusted certificates the driver infers and the kernel re-checks: nothing in them is a reason
//! to pass, only an input to a decidable check.

use crate::{Int, Sha256};
use serde::{Deserialize, Serialize};

/// solidity-lean's `Assemble.Cert`, field for field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Cert {
    pub offsets: Vec<u64>,
    pub needs: Vec<u32>,
    /// A bound on memory; `2^140` for a program whose memory the checker does not bound.
    pub top: Int,
    pub turned: Vec<u32>,
    pub costs: Vec<u64>,
    /// `some false` data, `some true` a return label, `none` unread.
    pub types: Vec<Vec<Option<bool>>>,
    pub rets: Vec<u32>,
    pub env: bool,
    pub reads: bool,
    pub calls: bool,
    pub creates: bool,
}

/// Which loop checker the certificate is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum AsmRoute {
    /// `AssembleLoop.checkL`.
    Loop,
    /// `AssembleLoop.checkK`, with the constants each block is entered with.
    Known,
    /// The checker with contexts (`AssembleCtx.checkC`), on `ctxs` (since 1.5).
    Contexts,
    /// The checker of recursive code (`AssembleRec`), on `frames` (since 1.5).
    Recursive,
}

/// solidity-lean's `AssembleCtx.Ctx`: one context a block is entered in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Ctx {
    pub need: u32,
    pub max: u32,
    /// `some false` data, `some true` a return label, `none` unread.
    pub types: Vec<Option<bool>>,
    /// What each word is known to be: the blocks a label may name, or `none`.
    pub labs: Vec<Option<Vec<u32>>>,
    /// Each successor and the context it enters in.
    pub succ: Vec<(u32, u32)>,
    pub rets: Vec<u32>,
}

/// solidity-lean's `AssembleRec.Frames`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Frames {
    /// `blocks`.
    pub blocks: Vec<u32>,
    /// `calls`: each call's return block, the words it keeps and its frame position.
    pub calls: Vec<(u32, Vec<Option<bool>>, Option<u32>)>,
}

/// An assembly certificate for one final EVM IR stage and its bytecode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AsmCert {
    /// The stage document it is for (`Evm6.json`).
    pub stage: String,
    /// That document's SHA-256.
    pub stage_sha256: Sha256,
    /// The runtime bytecode's SHA-256.
    pub bytecode_sha256: Sha256,
    /// The checker it is for.
    pub route: AsmRoute,
    /// The certificate.
    pub cert: Cert,
    /// The highest stack height each block reaches.
    pub maxs: Vec<u32>,
    /// For the known-constants checker, the constants each block is entered with, by stack word.
    pub knowns: Option<Vec<Vec<Option<Int>>>>,
    /// For the contexts checker, each block's contexts: with `cert` as its `base`, the
    /// `AssembleCtx.CtxCert` (since 1.5).
    #[serde(default)]
    pub ctxs: Option<Vec<Vec<Ctx>>>,
    /// For the recursive checker, the frames (since 1.5).
    #[serde(default)]
    pub frames: Option<Frames>,
    /// The blocks the certificate skips (made unreachable from the selector slice it covers), as
    /// the contexts gas inference chose them (since 1.5).
    #[serde(default)]
    pub skipped: Vec<u32>,
    /// The gas bound the certificate gives: 22100 times the final EVM IR's block fuel times the
    /// highest cost, plus memory (since 1.5).
    #[serde(default)]
    pub gas_bound: Option<Int>,
}

/// How a loop's limit is read.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Limit {
    /// A literal.
    Literal(Int),
    /// The calldata word of the parameter with this index.
    Arg(u32),
    /// The storage word at this slot.
    Slot(Int),
}

/// What the resource bound decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum FuelVerdict {
    /// The loop's runs fit below 2^64 gas.
    Bounded,
    /// They do not.
    OutOfGas,
    /// The loop is outside what the bound covers.
    Unsupported,
}

/// Deprecated since 1.6, never written: use [`LoopFuel`], whose numbers are integers of any size.
///
/// Untrusted resource numbers of one counted loop, which `Verify.Gas.FixedFuel.verdictOf` and
/// the loop resource module re-check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FixedFuel {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector, when the bound is restricted to it.
    pub selector: Option<u32>,
    /// The final EVM IR stage document.
    pub final_evm_ir: String,
    /// The loop's header block.
    pub header: u32,
    /// The items one iteration executes.
    pub body: u64,
    /// The items from the header to the end.
    pub exit: u64,
    /// The items before the loop.
    pub entry: u64,
    /// The block fuel of the whole run.
    pub fuel: u64,
    /// The iteration limit, if it is a literal (else `null`, with `limit` saying where it is
    /// read).
    pub iterations: Option<Int>,
    /// Where the limit is read.
    pub limit: Limit,
    /// The highest cost of one item.
    pub max_item_cost: u64,
    /// The memory expansion cost bound.
    pub memory: Int,
    /// The gas one iteration costs at most.
    pub per_iteration_gas: Int,
    /// The gas outside the iterations at most.
    pub exit_gas: Int,
    /// The bound `iterations * per_iteration_gas + exit_gas`, when the limit is a literal.
    pub gas: Option<Int>,
    /// The largest iteration count below 2^64 gas.
    pub max_iterations: Int,
    /// What the numbers decide.
    pub verdict: FuelVerdict,
    /// Why, for any verdict but `bounded`.
    pub why: Option<String>,
}

/// The numbers of a loop's resource bound, all integers of any size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FuelNumbers {
    /// The loop's header block.
    pub header: u32,
    /// The items one iteration executes.
    pub body: Int,
    /// The items from the header to the end.
    pub exit: Int,
    /// The items before the loop.
    pub entry: Int,
    /// The block fuel of the whole run.
    pub fuel: Int,
    /// The iteration limit, if it is a literal.
    pub iterations: Option<Int>,
    /// Where the limit is read.
    pub limit: Limit,
    /// The highest cost of one item.
    pub max_item_cost: Int,
    /// The memory expansion cost bound.
    pub memory: Int,
    /// The gas one iteration costs at most.
    pub per_iteration_gas: Int,
    /// The gas outside the iterations at most.
    pub exit_gas: Int,
    /// The bound, when the limit is a literal.
    pub gas: Option<Int>,
    /// The largest iteration count below 2^64 gas, or -1 when none fits.
    pub max_iterations: Int,
}

/// What a loop's resource bound decides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum FuelOutcome {
    /// The loop's runs fit below 2^64 gas.
    Bounded(FuelNumbers),
    /// They do not.
    OutOfGas {
        /// The numbers.
        numbers: FuelNumbers,
        /// Why, in words.
        why: String,
    },
    /// The loop is outside what the bound covers.
    Unsupported {
        /// Why, in words.
        why: String,
    },
}

/// Untrusted resource numbers of one counted loop, which the kernel re-checks (since 1.6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopFuel {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector, when the bound is restricted to it.
    pub selector: Option<u32>,
    /// The final EVM IR stage document (`Evm8.json`).
    pub final_evm_ir: String,
    /// What the bound decides, with its numbers.
    pub outcome: FuelOutcome,
}
