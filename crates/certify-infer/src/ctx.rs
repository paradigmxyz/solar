//! The certificate of the assembly checker with contexts (\`AssembleCtx.CtxCert\`), inferred, and
//! the gas certificate of the checker with contexts and gas (\`AssembleCtxGas.checkXL\`).
//!
//! A program whose internal functions are entered at several stack heights gets one context per
//! distinct (entry height, entry types, entry labels) a flow analysis from block 0 reaches, each
//! with the context every successor enters in. It mirrors \`AssembleCutSim.blockOkC\` for heights
//! and types and \`AssembleCtxTrack.exits\` for labels. Nothing here is trusted: the kernel's
//! evaluation of the checker re-derives every claim.

use crate::{
    asm::{Ctx, Mode, Ty, run_block},
    gas,
    program::{I, blocks, dropped, layout},
};
use alloy_primitives::{U256, aliases::U512};
use solar_certify_schema::stage::evm::Program;
use std::collections::{BTreeMap, BTreeSet};

/// The labels a stack word may hold, sorted, or \`None\` for a word that is not a label.
pub type Labels = Option<Vec<usize>>;

/// Effects that leave no result (\`AssembleCtxTrack.pushesE\`).
const NOPUSH: &[&str] = &[
    "mstore",
    "mstore8",
    "sstore",
    "tstore",
    "calldatacopy",
    "mcopy",
    "codecopy",
    "returndatacopy",
];

/// The inference's refusal, as the command line's error line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtxError(pub String);

impl std::fmt::Display for CtxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error: {}", self.0)
    }
}

impl std::error::Error for CtxError {}

fn fail<T>(s: String) -> Result<T, CtxError> {
    Err(CtxError(s))
}

/// One context of a block (\`AssembleCtx.Ctx\`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    /// The entry height.
    pub need: i64,
    /// The highest entry height.
    pub max: i64,
    /// The entry types.
    pub types: Vec<Ty>,
    /// The labels each entry word may hold, without trailing non-labels.
    pub labs: Vec<Labels>,
    /// The context each successor block is entered in: (block, context index).
    pub succ: Vec<(usize, usize)>,
    /// The labels the block may return to in this context.
    pub rets: Vec<usize>,
}

/// \`AssembleCtx.CtxCert\`: the base certificate's fields and the contexts of each block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtxCert {
    /// Each labelled block's offset.
    pub offsets: Vec<u64>,
    /// The final branches the assembler turned around.
    pub turned: Vec<usize>,
    /// Each block's items.
    pub costs: Vec<u64>,
    /// The labels the program pushes, sorted.
    pub rets: Vec<usize>,
    /// Whether it reads CALLER or hashes.
    pub env: bool,
    /// Whether it reads the block or transaction environment.
    pub reads: bool,
    /// Whether it makes a static call or reads return data.
    pub calls: bool,
    /// The contexts of each block.
    pub ctxs: Vec<Vec<Context>>,
}

type Exit = (usize, i64, Vec<Ty>, Vec<Labels>);

fn swap<T: Clone + Default>(xs: &[T], i: usize) -> Vec<T> {
    let size = xs.len().max(i + 2);
    let at = |j: usize| xs.get(j).cloned().unwrap_or_default();
    (0..size)
        .map(|j| {
            if j == 0 {
                at(i + 1)
            } else if j == i + 1 {
                at(0)
            } else {
                at(j)
            }
        })
        .collect()
}

fn padded<T: Clone + Default>(x: &[T], k: usize) -> Vec<T> {
    let mut v = x.to_vec();
    if v.len() < k {
        v.resize(k, T::default());
    }
    v
}

fn tail<T: Clone>(v: &[T], k: usize) -> Vec<T> {
    v.get(k..).map(<[T]>::to_vec).unwrap_or_default()
}

fn cons<T: Clone>(x: T, v: &[T]) -> Vec<T> {
    std::iter::once(x).chain(v.iter().cloned()).collect()
}

fn ctx_need(op: &str) -> Option<i64> {
    match op {
        "add" | "mul" | "sub" | "div" | "sdiv" | "mod" | "smod" | "signextend" | "exp" | "lt"
        | "gt" | "slt" | "sgt" | "eq" | "and" | "or" | "xor" | "byte" | "shl" | "shr" | "sar" => {
            Some(2)
        }
        "iszero" | "not" => Some(1),
        "calldatasize" => Some(0),
        _ => None,
    }
}

/// The run of block \`b\` from the context (\`h\`, \`ty\`, \`labs\`): its exits and the labels it
/// pushes.
fn run_ctx(
    blocks: &[Vec<I>],
    turned: &[usize],
    b: usize,
    mut h: i64,
    ty: &[Ty],
    labs: &[Labels],
) -> Result<(Vec<Exit>, Vec<usize>), CtxError> {
    let instrs = &blocks[b];
    let (mut ty, mut labs) = (ty.to_vec(), labs.to_vec());
    let (mut exits, mut pushed) = (Vec::new(), Vec::new());
    let need = |h: i64, k: i64| {
        if h < k { fail(format!("block {b} needs {k} words at height {h}")) } else { Ok(()) }
    };
    let at = |ty: &[Ty], j: usize| ty.get(j).copied().flatten();
    for (k, i) in instrs.iter().enumerate() {
        if turned.contains(&b) && k + 2 == instrs.len() {
            need(h, 1)?;
            let (I::Jumpi(t), I::Jump(e)) = (i, &instrs[k + 1]) else { unreachable!("turned") };
            exits.push((*t, h - 1, tail(&ty, 1), tail(&labs, 1)));
            exits.push((*e, h - 1, tail(&ty, 1), tail(&labs, 1)));
            return Ok((exits, pushed));
        }
        if dropped(blocks, b, k) {
            if *i != I::Stop {
                exits.push((b + 1, h, ty, labs));
            }
            return Ok((exits, pushed));
        }
        let effect =
            |name: &str, arity: u32, h: &mut i64, ty: &mut Vec<Ty>, labs: &mut Vec<Labels>| {
                need(*h, arity as i64)?;
                let a = arity as usize;
                if NOPUSH.contains(&name) || name == "log" {
                    *h -= arity as i64;
                    *ty = tail(ty, a);
                    *labs = tail(labs, a);
                } else {
                    *h += 1 - arity as i64;
                    *ty = cons(Some(false), &tail(ty, a));
                    *labs = cons(None, &tail(labs, a));
                }
                Ok::<_, CtxError>(())
            };
        match i {
            I::Push(_) | I::Stack("returndatasize") => {
                h += 1;
                ty = cons(Some(false), &ty);
                labs = cons(None, &labs);
            }
            I::Dup(j) => {
                let j = *j as usize;
                need(h, j as i64 + 1)?;
                h += 1;
                ty = cons(at(&ty, j), &ty);
                labs = cons(padded(&labs, j + 1)[j].clone(), &labs);
            }
            I::Swap(j) => {
                let j = *j as usize;
                need(h, j as i64 + 2)?;
                ty = swap(&ty, j);
                labs = swap(&padded(&labs, h.max(0) as usize), j);
            }
            I::Stack("pop") => {
                need(h, 1)?;
                h -= 1;
                ty = tail(&ty, 1);
                labs = tail(&labs, 1);
            }
            I::Stack(op) => {
                let Some(nd) = ctx_need(op) else {
                    return fail(format!("block {b}: stack op {op} outside the fragment"));
                };
                need(h, nd)?;
                h += 1 - nd;
                ty = cons(Some(false), &tail(&ty, nd as usize));
                labs = cons(None, &tail(&labs, nd as usize));
            }
            I::Load => {
                need(h, 1)?;
                ty = cons(Some(false), &tail(&ty, 1));
                labs = cons(None, &tail(&labs, 1));
            }
            I::Store => {
                need(h, 2)?;
                h -= 2;
                ty = tail(&ty, 2);
                labs = tail(&labs, 2);
            }
            I::Mem(op) => return fail(format!("block {b}: memory op {op} outside the fragment")),
            I::Log(_, arity) => effect("log", *arity, &mut h, &mut ty, &mut labs)?,
            I::Env(_, arity) => effect("env", *arity, &mut h, &mut ty, &mut labs)?,
            I::Effect(name, arity) => effect(name, *arity, &mut h, &mut ty, &mut labs)?,
            I::Other(s) if s.replace(' ', "") == ".effect(.call.staticcall)6" => {
                effect("staticcall", 6, &mut h, &mut ty, &mut labs)?;
            }
            I::Other(s) => return fail(format!("block {b}: {s} outside the fragment")),
            I::Invalid => return fail(format!("block {b}: .invalid outside the fragment")),
            I::JumpTable(_) => {
                return fail(format!("block {b}: {} outside the fragment", i.py_repr()));
            }
            I::Jump(t) => {
                exits.push((*t, h, ty, labs));
                return Ok((exits, pushed));
            }
            I::Jumpi(t) => {
                need(h, 1)?;
                h -= 1;
                ty = tail(&ty, 1);
                labs = tail(&labs, 1);
                exits.push((*t, h, ty.clone(), labs.clone()));
            }
            I::PushLabel(t) => {
                pushed.push(*t);
                h += 1;
                ty = cons(Some(true), &ty);
                labs = cons(Some(vec![*t]), &labs);
            }
            I::JumpDyn => {
                need(h, 1)?;
                let Some(Some(ts)) = labs.first().cloned() else {
                    return fail(format!("block {b}: a dynamic jump to an unknown word"));
                };
                for t in ts {
                    exits.push((t, h - 1, tail(&ty, 1), tail(&labs, 1)));
                }
                return Ok((exits, pushed));
            }
            I::Stop | I::Ret | I::Revert => return Ok((exits, pushed)),
            I::JumpiDyn => return fail(format!("block {b}: {} outside the fragment", i.py_repr())),
        }
    }
    exits.push((b + 1, h, ty, labs));
    Ok((exits, pushed))
}

type Entry = (i64, i64, Vec<Ty>, Vec<Labels>);

fn norm(ty: &[Ty], labs: &[Labels], h: i64) -> (Vec<Ty>, Vec<Labels>) {
    let h = h.max(0) as usize;
    let ty = (0..h).map(|i| ty.get(i).copied().flatten()).collect();
    let mut labs: Vec<Labels> = (0..h).map(|i| labs.get(i).cloned().flatten()).collect();
    while labs.last() == Some(&None) {
        labs.pop();
    }
    for l in labs.iter_mut().flatten() {
        l.sort_unstable();
    }
    (ty, labs)
}

fn merge(a: &Entry, b: &Entry) -> Entry {
    let need = a.0.min(b.0);
    let ty = (0..need.max(0) as usize)
        .map(|i| if a.2.get(i) == b.2.get(i) { a.2[i] } else { None })
        .collect();
    (need, a.1.max(b.1), ty, a.3.clone())
}

/// The certificate of the checker with contexts for \`program\` and its bytecode.
pub fn infer_ctx(program: &Program, code: &[u8]) -> Result<CtxCert, CtxError> {
    let blocks = blocks(program);
    let n = blocks.len();
    let lay = layout(&blocks, code).map_err(CtxError)?;
    let mut ctxs: Vec<Vec<Entry>> = vec![Vec::new(); n];
    let mut succ: BTreeMap<(usize, usize), BTreeMap<usize, usize>> = BTreeMap::new();
    let mut pushes: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    if n > 0 {
        ctxs[0].push((0, 0, Vec::new(), Vec::new()));
    }
    let mut work = if n > 0 { vec![(0, 0)] } else { Vec::new() };
    let mut steps = 0;
    while let Some((b, j)) = work.pop() {
        steps += 1;
        if steps > 100_000 {
            return fail("the contexts do not settle".to_string());
        }
        let (need, mx, ty, labs) = ctxs[b][j].clone();
        let (exits, pushed) = run_ctx(&blocks, &lay.turned, b, need, &ty, &labs)?;
        pushes.insert((b, j), pushed);
        let mut m = BTreeMap::new();
        for (t, th, tty, tlabs) in exits {
            if t >= n {
                continue;
            }
            let (nty, nlabs) = norm(&tty, &tlabs, th);
            let new = (th, th + (mx - need), nty, nlabs);
            if t == b {
                let old = &ctxs[b][j];
                if merge(old, &new) != *old {
                    return fail(format!("block {b} jumps to itself in another context"));
                }
                continue;
            }
            let idx = match ctxs[t].iter().position(|x| x.3 == new.3) {
                None => {
                    ctxs[t].push(new);
                    work.push((t, ctxs[t].len() - 1));
                    ctxs[t].len() - 1
                }
                Some(idx) => {
                    let merged = merge(&ctxs[t][idx], &new);
                    if merged != ctxs[t][idx] {
                        ctxs[t][idx] = merged;
                        work.push((t, idx));
                    }
                    idx
                }
            };
            if m.get(&t).is_some_and(|&x| x != idx) {
                return fail(format!("block {b} enters block {t} in two contexts"));
            }
            m.insert(t, idx);
        }
        succ.insert((b, j), m);
    }
    let costs = blocks
        .iter()
        .enumerate()
        .map(|(b, instrs)| {
            let mut items = 0;
            for (k, i) in instrs.iter().enumerate() {
                if lay.turned.contains(&b) && k + 2 == instrs.len() {
                    items += 3;
                    break;
                }
                items += i.lower_len() as u64;
            }
            u64::from(lay.labelled.contains(&b)) + items
        })
        .collect();
    let flat = || blocks.iter().flatten();
    let rets: BTreeSet<usize> =
        flat().filter_map(|i| if let I::PushLabel(t) = i { Some(*t) } else { None }).collect();
    let env = flat().any(|i| matches!(i, I::Effect("caller" | "keccak256", _)));
    let reads = flat().any(|i| matches!(i, I::Env(..)));
    let calls = flat().any(|i| {
        matches!(i, I::Other(s) if s.contains("staticcall"))
            || matches!(
                i,
                I::Stack("returndatasize") | I::Effect("returndatasize" | "returndatacopy", _)
            )
    });
    let ctxs = ctxs
        .into_iter()
        .enumerate()
        .map(|(b, row)| {
            row.into_iter()
                .enumerate()
                .map(|(j, (need, max, types, labs))| {
                    let mut r: BTreeSet<usize> =
                        pushes.get(&(b, j)).into_iter().flatten().copied().collect();
                    r.extend(labs.iter().flatten().flatten());
                    Context {
                        need,
                        max,
                        types,
                        labs,
                        succ: succ
                            .get(&(b, j))
                            .map(|m| m.iter().map(|(&t, &i)| (t, i)).collect())
                            .unwrap_or_default(),
                        rets: r.into_iter().collect(),
                    }
                })
                .collect()
        })
        .collect();
    Ok(CtxCert {
        offsets: lay.offsets,
        turned: lay.turned,
        costs,
        rets: rets.into_iter().collect(),
        env,
        reads,
        calls,
        ctxs,
    })
}

/// Which blocks the gas certificate leaves unchecked (\`F\`): blocks outside the loop checker's
/// fragment that no call of the statement reaches, which a separate stage proves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    /// These blocks.
    Blocks(Vec<usize>),
    /// Every block but the dispatcher (blocks 0 and 1) and those reachable from this one.
    SliceFrom(usize),
    /// As \`SliceFrom\`, from the block the dispatcher jumps to on this selector.
    Selector(U256),
}

/// The gas certificate of \`AssembleCtxGas.checkXL\`: the context certificate with the memory
/// bound and flags of the checked blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtxGas {
    /// The context certificate, with the unchecked blocks' costs zero.
    pub cert: CtxCert,
    /// The memory bound of the checked blocks.
    pub top: U512,
    /// Whether a checked block reads CALLER or hashes.
    pub env: bool,
    /// Whether a checked block reads the environment.
    pub reads: bool,
    /// The unchecked blocks.
    pub skipped: Vec<usize>,
    /// What the inference found on the way, for people.
    pub notes: Vec<String>,
}

impl CtxGas {
    /// \`AssembleLoop.gasBoundL\` of the certificate for \`fuel\` blocks.
    pub fn gas_bound(&self, fuel: U512) -> U512 {
        gas::gas_bound(fuel, &self.cert.costs, self.top)
    }
}

/// The gas certificate of the checker with contexts and gas, with the blocks \`skip\` leaves
/// unchecked.
pub fn ctx_gas(program: &Program, code: &[u8], skip: &Skip) -> Result<CtxGas, CtxError> {
    let blocks = blocks(program);
    let n = blocks.len();
    // NOTE: the slice follows jumps, conditional jumps, pushed labels and fall-through; it is
    // untrusted (a block left out is checked, and the guard stage proves no call enters a skipped
    // one), so a wrong slice only makes a proof fail.
    let succ = |b: usize| {
        let (mut out, mut term) = (BTreeSet::new(), false);
        for i in &blocks[b] {
            match i {
                I::Jump(t) => {
                    out.insert(*t);
                    term = true;
                    break;
                }
                I::Jumpi(t) | I::PushLabel(t) => {
                    out.insert(*t);
                }
                I::Ret | I::Revert | I::Stop | I::JumpDyn => {
                    term = true;
                    break;
                }
                _ => {}
            }
        }
        if !term {
            out.insert(b + 1);
        }
        out
    };
    let mut notes = Vec::new();
    let slice_from = match skip {
        Skip::Selector(sel) => {
            let mut hits = BTreeSet::new();
            for bl in &blocks {
                for w in bl.windows(3) {
                    if let [I::Push(v), I::Stack("eq"), I::Jumpi(t)] = w
                        && v == sel
                    {
                        hits.insert(*t);
                    }
                }
            }
            if hits.len() != 1 {
                let hits: Vec<_> = hits.iter().map(ToString::to_string).collect();
                return fail(format!(
                    "the dispatcher jumps on selector {sel:#x} to [{}], not one block",
                    hits.join(", ")
                ));
            }
            let t = *hits.first().expect("one hit");
            notes.push(format!("selector {sel:#x}: block {t}"));
            Some(t)
        }
        Skip::SliceFrom(b) => Some(*b),
        Skip::Blocks(_) => None,
    };
    let skipped: Vec<usize> = match (slice_from, skip) {
        (Some(from), _) => {
            let (mut seen, mut work) = (BTreeSet::from([0, 1]), vec![from]);
            while let Some(b) = work.pop() {
                if b >= n || !seen.insert(b) {
                    continue;
                }
                work.extend(succ(b));
            }
            (0..n).filter(|b| !seen.contains(b)).collect()
        }
        (None, Skip::Blocks(bs)) => {
            let mut bs = bs.clone();
            bs.sort_unstable();
            bs
        }
        (None, _) => unreachable!("a slice"),
    };
    if skipped.iter().any(|&b| b == 0 || b >= n) {
        return fail("--skip names the entry block or a block past the program".to_string());
    }
    let lay = layout(&blocks, code).map_err(CtxError)?;
    let mut cert = infer_ctx(program, code)?;
    // A skipped block is never entered (the guard stage), so it needs no items: the bound's
    // largest block is the largest one a call of the statement runs.
    for &b in &skipped {
        cert.costs[b] = 0;
    }
    let cx = Ctx { blocks: &blocks, turned: &lay.turned, rets: &cert.rets };
    let (mut top, mut bail) = (U512::ZERO, Vec::new());
    for b in (0..n).filter(|b| !skipped.contains(b)) {
        for x in &cert.ctxs[b] {
            let ty: Vec<Ty> = x.types.iter().map(|t| Some(t.unwrap_or(false))).collect();
            let (_, _, t) = run_block(&cx, b, x.need, &ty, Mode::default(), Some(&mut bail));
            top = top.max(t);
        }
    }
    if !bail.is_empty() {
        let bail: BTreeSet<usize> = bail.into_iter().collect();
        let bail: Vec<_> = bail.iter().map(ToString::to_string).collect();
        return fail(format!(
            "blocks [{}] reach memory at offsets the checker does not know",
            bail.join(", ")
        ));
    }
    let top = top.div_ceil(U512::from(32u8)) * U512::from(32u8);
    let checked = || (0..n).filter(|b| !skipped.contains(b)).flat_map(|b| &blocks[b]);
    let env = checked().any(|i| matches!(i, I::Effect("caller" | "keccak256", _)));
    let reads = checked().any(|i| matches!(i, I::Env(..)));
    Ok(CtxGas { cert, top, env, reads, skipped, notes })
}
