//! The assembly checker's certificate (`Assemble.Cert`), inferred: each labelled block's offset
//! (matched against the bytecode, which also decides which final branches the assembler turned
//! around), each block's lowest and highest entry stack height and the types of its entry words (a
//! flow analysis from block 0 that mirrors the checker's step), each block's budget (the items one
//! run of it executes), the memory bound, the blocks pushed labels name and whether the program
//! reads `CALLER` or hashes. It mirrors solidity-lean's `SolidCore.Refinement.Solar.AssembleInfer`.
//!
//! Nothing here is trusted: the kernel's evaluation of the checker re-derives every claim, so a
//! wrong inference only fails the proof.

use crate::program::{I, Layout, blocks, dropped, layout, return_labels};
use alloy_primitives::{U256, aliases::U512};
use solar_certify_schema::{
    Int,
    cert::{AsmRoute, Cert},
    stage::evm::Program,
};
use std::collections::BTreeMap;

/// The two-word stack operations of the checker's fragment (`Assemble.stackNeed`).
const STACK2: &[&str] = &[
    "add",
    "mul",
    "sub",
    "div",
    "sdiv",
    "mod",
    "smod",
    "signextend",
    "exp",
    "lt",
    "gt",
    "slt",
    "sgt",
    "eq",
    "and",
    "or",
    "xor",
    "byte",
    "shl",
    "shr",
    "sar",
];

/// The environment reads the checker executes (`Assemble.envRead`).
const ENV_READS: &[&str] =
    &["origin", "gasprice", "coinbase", "timestamp", "number", "gaslimit", "chainid"];

/// The effects of the checker's fragment.
const FRAGMENT_EFFECTS: &[&str] = &[
    "callvalue",
    "calldatasize",
    "caller",
    "address",
    "calldataload",
    "sload",
    "sstore",
    "keccak256",
];

/// The memory bound of a certificate for memory at offsets the checker does not know: every
/// memory a run below 2^256 gas pays for is at most 2^140 bytes (`AssembleLoop.size_le_of_cost`).
pub fn dyn_top() -> U512 {
    U512::from(1u8) << 140
}

/// A word's type at a block's entry: `Some(false)` data, `Some(true)` a return label, `None`
/// unread.
pub type Ty = Option<bool>;

/// The words a block's run knows, by stack position.
type Known = Vec<Option<U256>>;

/// A block's entry for the known-constants checker: need, highest height, types and constants.
type KnownEntry = (i64, i64, Vec<Ty>, Known);

fn need_of(op: &str) -> Option<(usize, i64)> {
    if STACK2.contains(&op) {
        Some((2, -1))
    } else if op == "iszero" || op == "not" {
        Some((1, 0))
    } else if op == "calldatasize" {
        Some((0, 1))
    } else {
        None
    }
}

fn at<T: Clone + Default>(v: &[T], i: usize) -> T {
    v.get(i).cloned().unwrap_or_default()
}

fn drop<T: Clone>(v: &[T], k: usize) -> Vec<T> {
    v.get(k..).map(<[T]>::to_vec).unwrap_or_default()
}

fn cons<T: Clone>(x: T, v: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(v.len() + 1);
    out.push(x);
    out.extend_from_slice(v);
    out
}

fn ty_swap(ty: &[Ty], i: usize) -> Vec<Ty> {
    let size = ty.len().max(i + 2);
    (0..size)
        .map(|j| {
            if j == 0 {
                at(ty, i + 1)
            } else if j == i + 1 {
                at(ty, 0)
            } else {
                at(ty, j)
            }
        })
        .collect()
}

/// `AssembleLoop.kSwap`: what SWAP i leaves known.
fn kswap(known: &Known, i: usize) -> Known {
    let rest = (known.len().saturating_sub(1)).max(i + 1);
    cons(
        at(known, i + 1),
        &(0..rest).map(|j| at(known, if j == i { 0 } else { j + 1 })).collect::<Vec<_>>(),
    )
}

/// `AssembleLoop.kOp`: the word a stack operation leaves known on top (ADD of two known words).
fn kop(op: &str, known: &Known) -> Option<U256> {
    match (op, at(known, 0), at(known, 1)) {
        ("add", Some(a), Some(b)) => Some(a.wrapping_add(b)),
        _ => None,
    }
}

/// An edge of a block's run: the target, the height, the types and the constants it carries.
#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub(crate) target: usize,
    pub(crate) height: i64,
    pub(crate) ty: Vec<Ty>,
    pub(crate) known: Known,
}

/// What a block's run does with a check's options.
#[derive(Clone, Copy, Default)]
pub(crate) struct Mode<'a> {
    /// `AssembleCut.checkC`: memory operations at any offset, GAS and CALLDATACOPY.
    pub(crate) dyn_: bool,
    /// `AssembleLoop.checkK`: the constants the block is entered with.
    pub(crate) kn: Option<&'a Known>,
}

pub(crate) struct Ctx<'a> {
    pub(crate) blocks: &'a [Vec<I>],
    pub(crate) turned: &'a [usize],
    pub(crate) rets: &'a [usize],
}

fn as_u512(w: U256) -> U512 {
    U512::from(w)
}

/// The run of block `b` from height `h` and entry types `ty` (`AssembleInfer.go`): its edges,
/// its items and the memory it reaches. A static run that stops at memory it cannot bound appends
/// the block to `bail`.
pub(crate) fn run_block(
    cx: &Ctx<'_>,
    b: usize,
    mut h: i64,
    ty: &[Ty],
    mode: Mode<'_>,
    mut bail: Option<&mut Vec<usize>>,
) -> (Vec<Edge>, i64, U512) {
    let Ctx { blocks, turned, rets } = *cx;
    let n = blocks.len();
    let instrs = &blocks[b];
    let (mut edges, mut items, mut top) = (Vec::new(), 0i64, U512::ZERO);
    let kn = mode.kn.is_some();
    let dyn_ = mode.dyn_;
    let mut known: Known = mode.kn.cloned().unwrap_or_default();
    let mut ty: Vec<Ty> = ty.to_vec();
    let two = |k: &Known| at(k, 0).is_some() && at(k, 1).is_some();
    let reach = |k: &Known, top: U512| match (at(k, 0), at(k, 1)) {
        (Some(a), Some(s)) if !s.is_zero() => top.max(as_u512(a) + as_u512(s)),
        _ => top,
    };
    let bail_at = |bail: &mut Option<&mut Vec<usize>>| {
        if let Some(v) = bail.as_deref_mut() {
            v.push(b);
        }
    };
    let edge = |target, height, ty: Vec<Ty>, known: Known| Edge { target, height, ty, known };
    for (k, i) in instrs.iter().enumerate() {
        if turned.contains(&b) && k + 2 == instrs.len() {
            let I::Jump(e) = instrs[instrs.len() - 1] else { unreachable!("a turned branch") };
            edges.push(edge(e, h - 1, drop(&ty, 1), drop(&known, 1)));
            edges.push(edge(b + 1, h - 1, drop(&ty, 1), drop(&known, 1)));
            return (edges, items + 3, top);
        }
        if dropped(blocks, b, k) {
            if *i != I::Stop {
                edges.push(edge(b + 1, h, ty, known));
            }
            return (edges, items, top);
        }
        match i {
            I::Jump(t) => {
                edges.push(edge(*t, h, ty, known));
                return (edges, items + 2, top);
            }
            I::Jumpi(t) => {
                edges.push(edge(*t, h - 1, drop(&ty, 1), drop(&known, 1)));
                items += 2;
                h -= 1;
                known = if kn { drop(&known, 1) } else { Vec::new() };
                ty = drop(&ty, 1);
                continue;
            }
            _ => {}
        }
        items += 1;
        match i {
            I::Push(v) => {
                h += 1;
                known = cons(Some(*v), &known);
                ty = cons(Some(false), &ty);
            }
            I::Dup(j) => {
                let j = *j as usize;
                known = cons(at(&known, j), &known);
                h += 1;
                ty = cons(at(&ty, j), &ty);
            }
            I::Swap(j) => {
                known = if kn { kswap(&known, *j as usize) } else { Vec::new() };
                ty = ty_swap(&ty, *j as usize);
            }
            I::Stack("pop") => {
                h -= 1;
                known = Vec::new();
                ty = drop(&ty, 1);
            }
            I::Stack(op) => {
                let Some((take, delta)) = need_of(op) else { return (edges, items, top) };
                h = (h + delta).max(0);
                known = cons(if kn { kop(op, &known) } else { None }, &drop(&known, take));
                ty = cons(Some(false), &drop(&ty, take));
            }
            I::Store if dyn_ => {
                top = dyn_top();
                h -= 2;
                known = Vec::new();
                ty = drop(&ty, 2);
            }
            I::Load if dyn_ => {
                top = dyn_top();
                known = Vec::new();
                ty = cons(Some(false), &drop(&ty, 1));
            }
            I::Effect("gas", 0) if dyn_ => {
                h += 1;
                known = Vec::new();
                ty = cons(Some(false), &ty);
            }
            I::Effect("calldatacopy", 3) if dyn_ => {
                top = dyn_top();
                h -= 3;
                known = Vec::new();
                ty = drop(&ty, 3);
            }
            I::Store => {
                let Some(off) = at(&known, 0) else {
                    bail_at(&mut bail);
                    return (edges, items, top);
                };
                top = top.max(as_u512(off) + U512::from(32u8));
                h -= 2;
                known = drop(&known, 2);
                ty = drop(&ty, 2);
            }
            I::Load => {
                let Some(off) = at(&known, 0) else {
                    bail_at(&mut bail);
                    return (edges, items, top);
                };
                top = top.max(as_u512(off) + U512::from(32u8));
                known = if kn { cons(None, &drop(&known, 1)) } else { Vec::new() };
                ty = cons(Some(false), &drop(&ty, 1));
            }
            I::Effect("caller", _) => {
                h += 1;
                known = cons(None, &known);
                ty = cons(Some(false), &ty);
            }
            I::Effect("callvalue" | "calldatasize" | "address", _) => {
                h += 1;
                known = Vec::new();
                ty = cons(Some(false), &ty);
            }
            I::Env(name, 0) if ENV_READS.contains(&name.as_str()) => {
                h += 1;
                known = Vec::new();
                ty = cons(Some(false), &ty);
            }
            I::Effect("calldataload", _) => {
                known = cons(None, &drop(&known, 1));
                ty = cons(Some(false), &drop(&ty, 1));
            }
            I::Effect("sload", _) => {
                known = Vec::new();
                ty = cons(Some(false), &drop(&ty, 1));
            }
            I::Effect("sstore", _) => {
                h -= 2;
                known = Vec::new();
                ty = drop(&ty, 2);
            }
            I::Effect("keccak256", _) => {
                if dyn_ {
                    top = dyn_top();
                } else {
                    if !two(&known) {
                        bail_at(&mut bail);
                    }
                    top = reach(&known, top);
                }
                h -= 1;
                known = Vec::new();
                ty = cons(Some(false), &drop(&ty, 2));
            }
            I::Log(topics, _) => {
                if dyn_ {
                    top = dyn_top();
                } else {
                    if !two(&known) {
                        bail_at(&mut bail);
                    }
                    top = reach(&known, top);
                }
                h -= *topics as i64 + 2;
                known = Vec::new();
                ty = drop(&ty, *topics as usize + 2);
            }
            I::PushLabel(_) => {
                h += 1;
                known = Vec::new();
                ty = cons(Some(true), &ty);
            }
            I::JumpDyn => {
                for &t in rets {
                    edges.push(edge(t, h - 1, drop(&ty, 1), drop(&known, 1)));
                }
                return (edges, items, top);
            }
            I::JumpiDyn => {
                // JUMPI to the return label on top when the word below it is not zero
                // (AssembleLoop.blockStepL): to every return label, and on otherwise.
                for &t in rets {
                    edges.push(edge(t, h - 2, drop(&ty, 2), drop(&known, 2)));
                }
                h -= 2;
                known = Vec::new();
                ty = drop(&ty, 2);
            }
            I::Ret | I::Revert => {
                if !dyn_ && !two(&known) {
                    bail_at(&mut bail);
                }
                return (edges, items - 1, if dyn_ { top } else { reach(&known, top) });
            }
            _ => return (edges, items - i64::from(*i == I::Stop), top),
        }
        h = h.max(0);
    }
    let _ = n;
    edges.push(edge(b + 1, h, ty, known));
    (edges, items, top)
}

pub(crate) fn meet(a: &[Ty], b: &[Ty]) -> Vec<Ty> {
    a.iter().zip(b).map(|(x, y)| if x == y { *x } else { None }).collect()
}

/// The constants two edges into a block both know: their common words, up to the shorter.
fn kmeet(a: &Known, b: &Known) -> Known {
    let mut out: Known = a.iter().zip(b).map(|(x, y)| if x == y { *x } else { None }).collect();
    while out.last() == Some(&None) {
        out.pop();
    }
    out
}

/// `Assemble.tyLe`: each word `want` types, `known` types the same.
pub(crate) fn ty_le(known: &[Ty], want: &[Ty]) -> bool {
    want.iter().enumerate().all(|(i, w)| w.is_none() || at(known, i) == *w)
}

/// Types as a Lean list literal.
pub fn lean_tys(ty: &[Ty]) -> String {
    let one = |t: &Ty| match t {
        None => "none",
        Some(true) => "some true",
        Some(false) => "some false",
    };
    format!("[{}]", ty.iter().map(one).collect::<Vec<_>>().join(", "))
}

/// Why the inference refuses a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InferError {
    /// The stack heights have no bound the checker accepts (a cycle that gains words).
    Unbounded(String),
    /// A block's lowest entry height is negative: an edge into it leaves fewer words than the
    /// stack holds, which the checker's heights (natural numbers) cannot state.
    Underflow(String),
    /// Anything else: the bytecode does not match the program, or a jump into a recursive head
    /// does not meet its entry.
    Other(String),
}

impl std::fmt::Display for InferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unbounded(s) | Self::Underflow(s) | Self::Other(s) => write!(f, "error: {s}"),
        }
    }
}

impl std::error::Error for InferError {}

/// The error for heights that do not settle: a cycle of edges along which the stack gains words,
/// so no highest entry heights satisfy the checker's bound on every edge.
fn gaining_cycle(blocks: &[Vec<I>], raised: &[Option<usize>], rising: &[usize]) -> InferError {
    let n = blocks.len();
    let mut b = rising.last().copied();
    for _ in 0..n {
        match b {
            Some(x) if raised[x].is_some() => b = raised[x],
            _ => break,
        }
    }
    let (mut cycle, mut seen) = (Vec::new(), std::collections::BTreeSet::new());
    while let Some(x) = b {
        if !seen.insert(x) {
            break;
        }
        cycle.push(x);
        b = raised[x];
    }
    if let Some(x) = b
        && let Some(p) = cycle.iter().position(|&c| c == x)
    {
        cycle.drain(..p);
    }
    cycle.reverse();
    let path = cycle
        .iter()
        .chain(cycle.first())
        .map(|c| format!("bb{c}"))
        .collect::<Vec<_>>()
        .join(" -> ");
    let dyn_: Vec<_> = cycle
        .iter()
        .filter(|&&c| blocks[c].last() == Some(&I::JumpDyn))
        .map(|c| format!("bb{c}"))
        .collect();
    let why = if dyn_.is_empty() {
        String::new()
    } else {
        format!(
            "; {} returns by a dynamic jump, which the checker sends to every return label, so a \
             return re-enters an earlier call's return site higher",
            dyn_.join(", ")
        )
    };
    InferError::Unbounded(format!(
        "the stack heights of the final EVM IR have no bound the assembly checker accepts: the \
         cycle {path} gains stack words on every round{why}"
    ))
}

/// A recursive function's cut point (`AssembleRec.checkR`): its highest entry height (the
/// run's), the height it is entered with from below and its entry types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// The highest entry height.
    pub high: i64,
    /// The entry height from below.
    pub need: i64,
    /// The entry types.
    pub ty: Vec<Ty>,
}

/// An inferred certificate, with the data beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inferred {
    /// `Assemble.Cert`.
    pub cert: Cert,
    /// The memory bound as a number (`dyn_top()` when unbounded).
    pub top: U512,
    /// The highest entry height of each block.
    pub maxs: Vec<i64>,
    /// The recursive heads, sorted.
    pub heads: Vec<usize>,
    /// For `checkK`, the constants each block is entered with.
    pub knowns: Option<Vec<Vec<Option<U256>>>>,
}

pub(crate) struct Common {
    pub(crate) blocks: Vec<Vec<I>>,
    pub(crate) layout: Layout,
    pub(crate) rets: Vec<usize>,
    pub(crate) env: bool,
    pub(crate) reads: bool,
}

impl Common {
    pub(crate) fn new(program: &Program, code: &[u8]) -> Result<Self, InferError> {
        let blocks = blocks(program);
        let layout = layout(&blocks, code).map_err(InferError::Other)?;
        let rets = return_labels(&blocks);
        let flat = || blocks.iter().flatten();
        let env = flat().any(|i| matches!(i, I::Effect("caller" | "keccak256", _)));
        let reads = flat().any(|i| matches!(i, I::Env(..)));
        Ok(Self { blocks, layout, rets, env, reads })
    }

    pub(crate) fn ctx(&self) -> Ctx<'_> {
        Ctx { blocks: &self.blocks, turned: &self.layout.turned, rets: &self.rets }
    }

    /// Each block's budget and the memory bound, from the settled entries; refused when a
    /// block's lowest entry height is negative ([`Self::underflow`]).
    pub(crate) fn finish(
        &self,
        needs: Vec<i64>,
        types: Vec<Vec<Ty>>,
        maxs: Vec<i64>,
        knowns: Option<Vec<Known>>,
        dyn_: bool,
        mut bail: Option<&mut Vec<usize>>,
    ) -> Result<Inferred, InferError> {
        let cx = self.ctx();
        let mode = |b: usize| Mode { dyn_, kn: knowns.as_ref().map(|k| &k[b]) };
        if let Some(e) = self.underflow(&needs, &types, &mode) {
            return Err(e);
        }
        let (mut costs, mut top) = (Vec::new(), U512::ZERO);
        for b in 0..self.blocks.len() {
            let (_, items, t) =
                run_block(&cx, b, needs[b], &types[b], mode(b), bail.as_deref_mut());
            costs.push(i64::from(self.layout.labelled.contains(&b)) + items);
            top = top.max(t);
        }
        if top != dyn_top() {
            top = top.div_ceil(U512::from(32u8)) * U512::from(32u8);
        }
        // The heights are natural numbers: `underflow` refused a negative one above.
        let nat = |v: i64| u32::try_from(v).expect("a height is a natural number");
        let cert = Cert {
            offsets: self.layout.offsets.clone(),
            needs: needs.iter().map(|&v| nat(v)).collect(),
            top: top.to_string().parse::<Int>().expect("a number"),
            turned: self.layout.turned.iter().map(|&b| b as u32).collect(),
            costs: costs.iter().map(|&c| u64::try_from(c).expect("a budget is natural")).collect(),
            types,
            rets: self.rets.iter().map(|&b| b as u32).collect(),
            env: self.env,
            reads: self.reads,
            // NOTE: the inference never admits CALL or CREATE: the fragment it follows has neither.
            calls: false,
            creates: false,
        };
        Ok(Inferred { cert, top, maxs, heads: Vec::new(), knowns })
    }

    /// The error for a negative lowest entry height, or none. A block's run clamps its height
    /// at zero after each instruction (`AssembleInfer.go`, as `asm_cert.py` does), but not the
    /// word a jump takes, so a block run from fewer words than it takes (such as a LOG of more
    /// words than are left) gives its jump's target a negative height, which `asm_cert.py`
    /// writes into a certificate Lean cannot state. Names the first such block, the block whose
    /// edge gives it that height, and where that block's own lowest height comes from.
    fn underflow<'a>(
        &self,
        needs: &[i64],
        types: &[Vec<Ty>],
        mode: &dyn Fn(usize) -> Mode<'a>,
    ) -> Option<InferError> {
        let t = needs.iter().position(|&h| h < 0)?;
        let cx = self.ctx();
        // The block whose edge into `t` has `t`'s lowest height, from the settled entries.
        let from = |t: usize| {
            (0..self.blocks.len()).find(|&b| {
                let (edges, _, _) = run_block(&cx, b, needs[b], &types[b], mode(b), None);
                edges.iter().any(|e| e.target == t && e.height == needs[t])
            })
        };
        let bb = |b: usize| format!("bb{b}");
        let Some(s) = from(t) else {
            return Some(InferError::Underflow(format!(
                "the stack heights of the final EVM IR have no entry height the assembly checker \
                 accepts: {} is entered with {} words",
                bb(t),
                needs[t]
            )));
        };
        let below = match from(s) {
            Some(r) if r != s => format!(" (from {})", bb(r)),
            _ => String::new(),
        };
        let returns = self.blocks[s].iter().any(|i| matches!(i, I::JumpDyn | I::JumpiDyn));
        let why = if returns {
            let rets = self.rets.iter().map(|&r| bb(r)).collect::<Vec<_>>().join(", ");
            format!(
                "; {} returns by a dynamic jump, which the checker sends to every return label \
                 ({rets}), so a return from one call site reaches the others, whose frames \
                 hold more words",
                bb(s)
            )
        } else {
            String::new()
        };
        Some(InferError::Underflow(format!(
            "the stack heights of the final EVM IR have no entry height the assembly checker \
             accepts: {} is entered with {} words from {}, whose run from its lowest entry \
             height, {} words{below}, takes more words than that{why}",
            bb(t),
            needs[t],
            bb(s),
            needs[s]
        )))
    }
}

pub(crate) fn pad(ty: &[Ty], need: i64) -> Vec<Ty> {
    let need = need.max(0) as usize;
    (0..need).map(|i| at(ty, i)).collect()
}

/// The certificate of `AssembleLoop.checkL` (or, with `dyn_`, `AssembleCut.checkC`), and the
/// highest entry heights. `heads` maps a recursive function's cut points to their entries,
/// which the run gives rather than the flow (`AssembleRec.checkR`); every jump into a head must
/// leave at least the head's height typed as the head's entry needs.
pub fn infer(
    program: &Program,
    code: &[u8],
    dyn_: bool,
    bail: Option<&mut Vec<usize>>,
    heads: &BTreeMap<usize, Head>,
) -> Result<Inferred, InferError> {
    let c = Common::new(program, code)?;
    let cx = c.ctx();
    let n = c.blocks.len();
    // (need, high, types)
    let mut entry: Vec<Option<(i64, i64, Vec<Ty>)>> = vec![None; n];
    if n > 0 {
        entry[0] = Some((0, 0, Vec::new()));
    }
    for (&t, hd) in heads {
        entry[t] = Some((hd.need, hd.high, hd.ty.clone()));
    }
    let mut raised = vec![None; n];
    let mut settled = false;
    let mut rising = Vec::new();
    // The needs and the types only fall and the highest entries are longest paths, so without a
    // cycle that gains height the rounds settle within n + 2 or so; 4 n + 8 is ample.
    for _ in 0..4 * n + 8 {
        let mut changed = false;
        rising.clear();
        for b in 0..n {
            let Some((need, high, ty)) = entry[b].clone() else { continue };
            let (edges, _, _) = run_block(
                &cx,
                b,
                need,
                &pad(&ty, need.min(ty.len() as i64)),
                Mode { dyn_, kn: None },
                None,
            );
            for e in edges {
                let t = e.target;
                if t >= n {
                    continue;
                }
                if let Some(hd) = heads.get(&t) {
                    if e.height < hd.need || !ty_le(&e.ty, &hd.ty) {
                        return Err(InferError::Other(format!(
                            "block {b} enters the recursive function's cut point at block {t} \
                             with {} words typed {}, where it needs {} typed {}: the frames below \
                             a recursive call are below every static entry type, so the caller's \
                             return label is untyped where it resumes (the checker has no stack \
                             relation over frames)",
                            e.height,
                            lean_tys(&pad(&e.ty, e.height.min(e.ty.len() as i64))),
                            hd.need,
                            lean_tys(&hd.ty)
                        )));
                    }
                    continue;
                }
                let mut new = (e.height, high + e.height - need, e.ty);
                let old = entry[t].clone();
                if let Some(old) = &old {
                    new = (old.0.min(new.0), old.1.max(new.1), meet(&old.2, &new.2));
                }
                if old.as_ref().is_none_or(|o| new.1 > o.1) {
                    raised[t] = Some(b);
                    rising.push(t);
                }
                if old.as_ref() != Some(&new) {
                    entry[t] = Some(new);
                    changed = true;
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err(gaining_cycle(&c.blocks, &raised, &rising));
    }
    let entry: Vec<_> = entry.into_iter().map(|e| e.unwrap_or((0, 0, Vec::new()))).collect();
    let needs: Vec<i64> = entry.iter().map(|e| e.0).collect();
    let types = entry.iter().map(|e| pad(&e.2, e.0)).collect();
    let maxs = entry.iter().map(|e| e.1).collect();
    let mut out = c.finish(needs, types, maxs, None, dyn_, bail)?;
    out.heads = heads.keys().copied().collect();
    Ok(out)
}

/// `infer` for `AssembleLoop.checkK`: the same fields and the constants each block is entered
/// with, the meet of what every edge into it knows (none for block 0, which the call enters with
/// an empty stack).
pub fn infer_known(
    program: &Program,
    code: &[u8],
    bail: Option<&mut Vec<usize>>,
) -> Result<Inferred, InferError> {
    let c = Common::new(program, code)?;
    let cx = c.ctx();
    let n = c.blocks.len();
    let mut entry: Vec<Option<KnownEntry>> = vec![None; n];
    if n > 0 {
        entry[0] = Some((0, 0, Vec::new(), Vec::new()));
    }
    let mut raised = vec![None; n];
    let mut settled = false;
    let mut rising = Vec::new();
    for _ in 0..4 * n + 8 {
        let mut changed = false;
        rising.clear();
        for b in 0..n {
            let Some((need, high, ty, kn)) = entry[b].clone() else { continue };
            let mode = Mode { dyn_: false, kn: Some(&kn) };
            let (edges, _, _) =
                run_block(&cx, b, need, &pad(&ty, need.min(ty.len() as i64)), mode, None);
            for e in edges {
                let t = e.target;
                if t >= n {
                    continue;
                }
                let mut new = (e.height, high + e.height - need, e.ty, kmeet(&e.known, &e.known));
                let old = entry[t].clone();
                if let Some(old) = &old {
                    new = (
                        old.0.min(new.0),
                        old.1.max(new.1),
                        meet(&old.2, &new.2),
                        if t == 0 { Vec::new() } else { kmeet(&old.3, &new.3) },
                    );
                } else if t == 0 {
                    new.3 = Vec::new();
                }
                if old.as_ref().is_none_or(|o| new.1 > o.1) {
                    raised[t] = Some(b);
                    rising.push(t);
                }
                if old.as_ref() != Some(&new) {
                    entry[t] = Some(new);
                    changed = true;
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err(gaining_cycle(&c.blocks, &raised, &rising));
    }
    let entry: Vec<_> =
        entry.into_iter().map(|e| e.unwrap_or((0, 0, Vec::new(), Vec::new()))).collect();
    let needs: Vec<i64> = entry.iter().map(|e| e.0).collect();
    let types = entry.iter().map(|e| pad(&e.2, e.0)).collect();
    let maxs = entry.iter().map(|e| e.1).collect();
    let knowns = entry.iter().map(|e| e.3.clone()).collect();
    c.finish(needs, types, maxs, Some(knowns), false, bail)
}

/// Which loop checker certifies the final EVM IR, and its certificate: `checkL` when it bounds
/// every memory access, else `checkK` when constants known across blocks bound them all, else
/// `checkL`'s certificate, whose check then fails as before. `checkL` comes first.
pub fn infer_route(program: &Program, code: &[u8]) -> Result<(AsmRoute, Inferred), InferError> {
    let mut bail = Vec::new();
    let inferred = infer(program, code, false, Some(&mut bail), &BTreeMap::new())?;
    if bail.is_empty() {
        return Ok((AsmRoute::Loop, inferred));
    }
    let mut bail_k = Vec::new();
    let known = infer_known(program, code, Some(&mut bail_k))?;
    if bail_k.is_empty() {
        return Ok((AsmRoute::Known, known));
    }
    Ok((AsmRoute::Loop, inferred))
}

/// Whether the checker for constant offsets (`checkL`) bounds every memory access.
pub fn static_ok(program: &Program, code: &[u8]) -> Result<bool, InferError> {
    let mut bail = Vec::new();
    infer(program, code, false, Some(&mut bail), &BTreeMap::new())?;
    Ok(bail.is_empty())
}

/// The first instruction outside the fragment the assembly checker executes, as its block and a
/// description, or `None`; with `dyn_`, outside the fragment of `AssembleCut.checkC` (GAS and
/// CALLDATACOPY besides).
pub fn outside(program: &Program, dyn_: bool) -> Option<(usize, String)> {
    for (b, instrs) in blocks(program).iter().enumerate() {
        for i in instrs {
            let ok = match i {
                I::Push(_)
                | I::Store
                | I::Load
                | I::Jump(_)
                | I::Jumpi(_)
                | I::PushLabel(_)
                | I::JumpDyn
                | I::JumpiDyn
                | I::Stop
                | I::Ret
                | I::Revert => true,
                I::Dup(j) | I::Swap(j) => *j < 16,
                I::Stack(op) => *op == "pop" || need_of(op).is_some(),
                I::Effect(name, arity) => {
                    FRAGMENT_EFFECTS.contains(name)
                        || (dyn_ && matches!((*name, *arity), ("gas", 0) | ("calldatacopy", 3)))
                }
                I::Log(topics, _) => *topics <= 4,
                I::Env(name, arity) => ENV_READS.contains(&name.as_str()) && *arity == 0,
                _ => false,
            };
            if !ok {
                return Some((b, i.py_repr()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use solar_certify_schema::{
        Word,
        stage::evm::{Block, Instr},
    };

    #[test]
    fn conditional_dynamic_jump_goes_to_every_return_label_and_on() {
        // The label on top, the condition below: a JUMPI to every return label with both words
        // gone, and on with the rest of the block (AssembleLoop.blockStepL).
        let push = Instr::Op {
            op: solar_certify_schema::stage::evm::MemoryOp::Stack {
                op: solar_certify_schema::stage::evm::Op::Push { value: Word::from_u64(1) },
            },
        };
        let p = Program {
            blocks: vec![
                Block {
                    label: 0,
                    instrs: vec![
                        push,
                        Instr::PushLabel { target: 1 },
                        Instr::JumpiDyn,
                        Instr::Stop,
                    ],
                },
                Block { label: 1, instrs: vec![Instr::Stop] },
            ],
        };
        let bs = blocks(&p);
        assert_eq!(bs[0][2], I::JumpiDyn);
        let cx = Ctx { blocks: &bs, turned: &[], rets: &[1] };
        let (edges, items, _) = run_block(&cx, 0, 0, &[], Mode::default(), None);
        let edges: Vec<_> = edges.iter().map(|e| (e.target, e.height, e.ty.clone())).collect();
        assert_eq!(edges, [(1, 0, vec![])]);
        assert_eq!(items, 3);
    }
}
