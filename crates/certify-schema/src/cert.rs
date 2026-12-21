//! Untrusted certificates the driver infers and the kernel re-checks: nothing in them is a reason
//! to pass, only an input to a decidable check.

use crate::{Int, Sha256};
use alloy_primitives::U256;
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
    /// The checker with contexts (`AssembleCtx.checkC`), on `ctxs`.
    Contexts,
    /// The checker of recursive code (`AssembleRec`), on `frames`.
    Recursive,
    /// The execution route's checker with contexts (`AssembleCtx.checkX`), on `ctxs`: one check
    /// per block and calling context, memory at any offset, no gas bound. Code without calls.
    RunContexts,
    /// The checker with contexts and constants known across blocks
    /// (`AssembleCtxKnown.checkXK`), on `ctxs` and `knowns`: one check per block and calling
    /// context, memory bounded by the constants each block is entered with.
    KnownContexts,
    /// The checker with bounded memory (`SolidCore.Refinement.Solar.AssembleCtxMem.checkXM`,
    /// sound by `AssembleCtxMem.forward_of_checkXM` and `stage_of_checkXM_gas` in
    /// `AssembleCtxMemSim.lean`), on the fields of `knownContexts` and `mem`: the memory of the
    /// blocks the known constants leave unbounded bounded by the decoded lengths of storage words.
    /// No gas bound.
    BoundedMemory,
}

impl AsmRoute {
    /// The route's name, as it is written.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Loop => "loop",
            Self::Known => "known",
            Self::Contexts => "contexts",
            Self::Recursive => "recursive",
            Self::RunContexts => "runContexts",
            Self::KnownContexts => "knownContexts",
            Self::BoundedMemory => "boundedMemory",
        }
    }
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
    /// `calls`: each call's return block, the words it keeps and its frame position. Lean's
    /// `Nat × List Ty × Option Nat` is `Nat × (List Ty × Option Nat)`, so each call is
    /// `[block, [kept, position]]`.
    pub calls: Vec<FrameCall>,
}

/// One call of [`Frames::calls`]: its return block, then the words it keeps (`some false`
/// data, `some true` a return label, `none` unread) and its frame position, nested as Lean's
/// `Nat × List Ty × Option Nat` is.
pub type FrameCall = (u32, (Vec<Option<bool>>, Option<u32>));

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
    /// `AssembleCtx.CtxCert`.
    pub ctxs: Option<Vec<Vec<Ctx>>>,
    /// For the recursive checker, the frames.
    pub frames: Option<Frames>,
    /// The blocks the certificate skips (made unreachable from the selector slice it covers), as
    /// the contexts gas inference chose them.
    pub skipped: Vec<u32>,
    /// The gas bound the certificate gives: 22100 times the final EVM IR's block fuel times the
    /// highest cost, plus memory.
    pub gas_bound: Option<Int>,
    /// For the checker with bounded memory, the memory bound of the blocks the known constants
    /// leave unbounded; `null` for every other route.
    pub mem: Option<MemBound>,
}

impl AsmCert {
    /// Whether the fields its route reads hold, as the pinned checker's reader and commands
    /// require them: `mem` is set for the route `boundedMemory` and for no other.
    ///
    /// On `runContexts`, `ctxs` is set and `gas_bound`, `knowns` and `frames` are not (the
    /// route checks every gas with the contexts alone). On `knownContexts` and `boundedMemory`,
    /// `ctxs` and `knowns` are set and `frames` is not; `knownContexts` states its gas bound
    /// and `boundedMemory` states none. On all three, `skipped` is empty (each checks every
    /// block), `cert.calls` is false (each is for code without calls), the base certificate has
    /// no needs, types or creations (each context has its own), and `maxs` has one entry per
    /// block of `ctxs`, the largest `max` of that block's contexts (0 for a block without one).
    /// On all three, `cert.top`, each word of `knowns` and `gas_bound`, which the checker
    /// reads as natural numbers, are not negative.
    ///
    /// The memory bound of `boundedMemory` names a slot and a block, each slot a word (not
    /// negative and below 2^256, where it would alias a lower slot), each block one of the
    /// program's (a row of `ctxs`), and none of its `base`, `per_word` and fuel numbers is
    /// negative. Returns every reason it does not hold.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let route = self.route.name();
        let bounded = self.route == AsmRoute::BoundedMemory;
        let mut why = Vec::new();
        match (&self.mem, bounded) {
            (Some(_), false) => why
                .push(format!("route {route} has a memory bound, which only boundedMemory states")),
            (None, true) => why.push(format!("route {route} has no memory bound")),
            _ => {}
        }
        if self.route == AsmRoute::RunContexts {
            if self.ctxs.is_none() {
                why.push(format!("the route {route} without ctxs"));
            }
            if self.gas_bound.is_some() {
                why.push(format!("the route {route} states no gas bound"));
            }
            if self.knowns.is_some() {
                why.push(format!("the route {route} takes no knowns"));
            }
            if self.frames.is_some() {
                why.push(format!("the route {route} takes no frames"));
            }
        }
        if matches!(self.route, AsmRoute::KnownContexts | AsmRoute::BoundedMemory) {
            if self.ctxs.is_none() {
                why.push(format!("route {route} has no ctxs"));
            }
            if self.knowns.is_none() {
                why.push(format!("route {route} has no knowns"));
            }
            if self.frames.is_some() {
                why.push(format!("the route {route} takes no frames"));
            }
        }
        if self.route == AsmRoute::KnownContexts && self.gas_bound.is_none() {
            why.push(format!(
                "the route {route} states its gas bound at the final EVM IR's fixed fuel, and \
                 gas_bound is null"
            ));
        }
        let contexts = matches!(
            self.route,
            AsmRoute::RunContexts | AsmRoute::KnownContexts | AsmRoute::BoundedMemory
        );
        if contexts {
            if !self.skipped.is_empty() {
                why.push(format!("the route {route} checks every block, so it skips none"));
            }
            if self.cert.calls {
                why.push(format!(
                    "the route {route} is for code without calls; code with calls takes \
                     certify_ctx"
                ));
            }
            let c = &self.cert;
            if !c.needs.iter().all(|&n| n == 0) || !c.types.iter().all(Vec::is_empty) || c.creates {
                why.push(
                    "the base of a certificate with contexts has no needs, types or creations"
                        .to_string(),
                );
            }
            if c.top.is_negative() {
                why.push(format!("the route {route}'s cert.top {} is negative", c.top.as_str()));
            }
            for (b, row) in self.knowns.iter().flatten().enumerate() {
                for w in row.iter().flatten().filter(|w| w.is_negative()) {
                    why.push(format!(
                        "the route {route}'s knowns give block {b} the word {}, which is negative",
                        w.as_str()
                    ));
                }
            }
            if let Some(g) = &self.gas_bound
                && g.is_negative()
            {
                why.push(format!("the route {route}'s gas bound {} is negative", g.as_str()));
            }
        }
        if contexts && let Some(ctxs) = &self.ctxs {
            if self.maxs.len() != ctxs.len() {
                why.push(format!(
                    "route {route}'s maxs has {} entries for the {} blocks of ctxs",
                    self.maxs.len(),
                    ctxs.len()
                ));
            }
            for (b, (&got, block)) in self.maxs.iter().zip(ctxs).enumerate() {
                let want = block.iter().map(|c| c.max).max().unwrap_or(0);
                if got != want {
                    why.push(format!(
                        "route {route}'s maxs gives block {b} {got}, not {want}, the largest max of its contexts"
                    ));
                }
            }
        }
        if bounded && self.gas_bound.is_some() {
            why.push(format!("route {route} has a gas bound"));
        }
        if bounded && let Some(mem) = &self.mem {
            if mem.slots.is_empty() {
                why.push("the memory bound names no slot".to_string());
            }
            if mem.blocks.is_empty() {
                why.push("the memory bound names no block".to_string());
            }
            if let Some(ctxs) = &self.ctxs {
                for b in mem.blocks.iter().filter(|&&b| b as usize >= ctxs.len()) {
                    why.push(format!(
                        "the memory bound's block {b} is not one of the program's {} blocks",
                        ctxs.len()
                    ));
                }
            }
            for slot in &mem.slots {
                if slot.is_negative() {
                    why.push(format!("the memory bound's slot {slot} is negative"));
                } else if U256::from_str_radix(slot.as_str(), 10).is_err() {
                    why.push(format!("the memory bound's slot {slot} is not below 2^256"));
                }
            }
            let fuel = &mem.fuel;
            for (name, n) in [
                ("base", &mem.base),
                ("per_word", &mem.per_word),
                ("fuel entry", &fuel.entry),
                ("fuel body", &fuel.body),
                ("fuel exit", &fuel.exit),
            ] {
                if n.is_negative() {
                    why.push(format!("the memory bound's {name} {n} is negative"));
                }
            }
        }
        if why.is_empty() { Ok(()) } else { Err(why) }
    }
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

/// Untrusted resource numbers of one counted loop, which the kernel re-checks.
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

/// How a storage word decodes to a length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum LengthDecode {
    /// The length of a Solidity `bytes` or `string` value (`Verify.Gas.Mem.bytesLen`): `v / 2`
    /// for the long form (`v` odd), `(v / 2) % 128` for the short form.
    SolidityBytes,
}

/// The block fuel of one call at a decoded length `len`: `entry + words(len) * body + exit`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MemFuel {
    /// The blocks a call enters at length 0, less `exit`.
    pub entry: Int,
    /// The blocks one more word of length adds.
    pub body: Int,
    /// The blocks after the copy.
    pub exit: Int,
}

/// solidity-lean's `Verify.Gas.Mem.MemBound`: the memory of the blocks the known constants do not
/// bound, by the decoded lengths of storage words, as `memTop = base + per_word * words(len)`
/// with `len` the largest decoded length over the slots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MemBound {
    /// The storage slots whose words' decoded lengths bound the memory, sorted, each a word: not
    /// negative and below 2^256.
    pub slots: Vec<Int>,
    /// How each slot's word decodes to a length.
    pub decode: LengthDecode,
    /// The memory at length 0, in bytes.
    pub base: Int,
    /// The memory one more word of length adds, in bytes.
    pub per_word: Int,
    /// The blocks whose memory the bound covers: those the known constants do not bound, sorted.
    pub blocks: Vec<u32>,
    /// The block fuel of one call.
    pub fuel: MemFuel,
}

/// The `asm_cert` shape of versions 2.0 to 2.4, which has no `mem`, and its reading as the
/// current one.
pub mod v2_4 {
    use super::{AsmRoute, Cert, Ctx, Frames};
    use crate::{Int, Sha256};
    use serde::{Deserialize, Serialize};

    /// `AsmCert` at 2.4: without `mem`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct AsmCert {
        pub stage: String,
        pub stage_sha256: Sha256,
        pub bytecode_sha256: Sha256,
        pub route: AsmRoute,
        pub cert: Cert,
        pub maxs: Vec<u32>,
        pub knowns: Option<Vec<Vec<Option<Int>>>>,
        pub ctxs: Option<Vec<Vec<Ctx>>>,
        pub frames: Option<Frames>,
        pub skipped: Vec<u32>,
        pub gas_bound: Option<Int>,
    }

    /// The certificate as the current version states it, without a memory bound.
    pub fn upgrade(old: AsmCert) -> super::AsmCert {
        let AsmCert {
            stage,
            stage_sha256,
            bytecode_sha256,
            route,
            cert,
            maxs,
            knowns,
            ctxs,
            frames,
            skipped,
            gas_bound,
        } = old;
        super::AsmCert {
            stage,
            stage_sha256,
            bytecode_sha256,
            route,
            cert,
            maxs,
            knowns,
            ctxs,
            frames,
            skipped,
            gas_bound,
            mem: None,
        }
    }
}
