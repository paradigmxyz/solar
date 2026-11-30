//! The fixed-fuel gas bound of a contract with one loop: the final EVM IR's loop and the numbers
//! of its resource obligation (`Verify.Gas.FixedFuel`).
//!
//! The loop checker's bound is `gasBoundL c n = 22100 * (n * bmax) + memory` at a block fuel `n`
//! where the final EVM IR ends. For a loop, `n` is `E + k * B + X` after `k` iterations, so the
//! obligation needs a bound `M` on `k` over every call (the caller reads it from the source
//! loop's shape). `B`, `E` and `X` come from the control flow here: the loop is the one strongly
//! connected component, with one entry block, its header. `B` is the longest path from the header
//! back to it, `X` the longest from the header to an end, and `E` the rest of the longest path
//! from the entry, so the fuel is `F = E + M * B + X`.
//!
//! The obligation is `G = 22100 * (F * bmax) + memory = M * perIter + exit`, where
//! `perIter = 22100 * (B * bmax)` and `exit = 22100 * ((E + X) * bmax) + memory`
//! (`Verify.Gas.FixedFuel.gasBoundL_eq`), and its verdict is `verdictOf`'s.

use crate::{
    asm::{self, InferError},
    gas,
    program::{I, blocks},
};
use alloy_primitives::{U256, aliases::U512};
use solar_certify_schema::{
    Int,
    cert::Limit,
    stage::evm::Program,
};
use std::collections::{BTreeMap, BTreeSet};

/// The loop or its control flow is outside what the fixed-fuel bound covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

fn unsupported<T>(why: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(why.into()))
}

/// Each block's successors; the number past the last block is the one end node.
pub(crate) fn successors(blocks: &[Vec<I>]) -> Result<Vec<Vec<usize>>, Unsupported> {
    let n = blocks.len();
    let rets: BTreeSet<usize> = blocks
        .iter()
        .flatten()
        .filter_map(|i| if let I::PushLabel(t) = i { Some(*t) } else { None })
        .collect();
    let mut succ = Vec::with_capacity(n + 1);
    for (b, instrs) in blocks.iter().enumerate() {
        let (mut out, mut falls) = (BTreeSet::new(), true);
        for i in instrs {
            match i {
                I::Jump(t) => {
                    out.insert(*t);
                    falls = false;
                    break;
                }
                I::Jumpi(t) => {
                    out.insert(*t);
                }
                I::JumpDyn => {
                    out.extend(&rets);
                    falls = false;
                    break;
                }
                I::Stop | I::Ret | I::Revert | I::Invalid => {
                    falls = false;
                    break;
                }
                I::JumpTable(targets) => {
                    out.extend(targets);
                    falls = false;
                    break;
                }
                I::Other(s) => {
                    return unsupported(format!(
                        "bb{b}: an instruction the stage does not follow: {}",
                        s.chars().take(60).collect::<String>()
                    ));
                }
                // NOTE: a conditional dynamic jump adds no edge here, as before; the loop
                // checker's own step sends it to every return label.
                _ => {}
            }
        }
        if falls {
            out.insert(b + 1);
        }
        let out: BTreeSet<usize> = out.into_iter().map(|t| t.min(n)).collect();
        succ.push(out.into_iter().collect());
    }
    succ.push(Vec::new());
    Ok(succ)
}

/// The strongly connected components (Tarjan's, without recursion).
pub(crate) fn sccs(succ: &[Vec<usize>]) -> Vec<BTreeSet<usize>> {
    let n = succ.len();
    let (mut index, mut low) = (vec![usize::MAX; n], vec![0; n]);
    let (mut on, mut stack, mut comps, mut counter) = (vec![false; n], Vec::new(), Vec::new(), 0);
    for v in 0..n {
        if index[v] != usize::MAX {
            continue;
        }
        let mut work = vec![(v, 0usize)];
        index[v] = counter;
        low[v] = counter;
        counter += 1;
        stack.push(v);
        on[v] = true;
        while let Some(&mut (u, ref mut next)) = work.last_mut() {
            if let Some(&w) = succ[u].get(*next) {
                *next += 1;
                if index[w] == usize::MAX {
                    index[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    stack.push(w);
                    on[w] = true;
                    work.push((w, 0));
                } else if on[w] {
                    low[u] = low[u].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(p, _)) = work.last() {
                    low[p] = low[p].min(low[u]);
                }
                if low[u] == index[u] {
                    let mut comp = BTreeSet::new();
                    loop {
                        let x = stack.pop().expect("on the stack");
                        on[x] = false;
                        comp.insert(x);
                        if x == u {
                            break;
                        }
                    }
                    comps.push(comp);
                }
            }
        }
    }
    comps
}

/// Longest path weights from `src` in an acyclic graph (an error on a cycle), over `nodes`.
pub(crate) fn longest(
    succ: &[Vec<usize>],
    src: usize,
    weight: impl Fn(usize) -> U512,
    nodes: Option<&BTreeSet<usize>>,
) -> Result<BTreeMap<usize, U512>, Unsupported> {
    let inside = |w: usize| nodes.is_none_or(|s| s.contains(&w));
    let (mut order, mut state) = (Vec::new(), BTreeMap::new());
    let mut stack = vec![(src, 0usize)];
    state.insert(src, 1u8);
    while let Some(&mut (u, ref mut next)) = stack.last_mut() {
        let Some(&w) = succ[u].get(*next) else {
            stack.pop();
            state.insert(u, 2);
            order.push(u);
            continue;
        };
        *next += 1;
        if !inside(w) {
            continue;
        }
        match state.get(&w) {
            Some(1) => {
                return unsupported(
                    "a cycle besides the loop's back edges (a nested or irreducible loop)",
                );
            }
            Some(_) => {}
            None => {
                state.insert(w, 1);
                stack.push((w, 0));
            }
        }
    }
    let mut best: BTreeMap<usize, U512> = BTreeMap::new();
    for &v in order.iter().rev() {
        let base = if v == src { Some(weight(v)) } else { best.get(&v).copied() };
        let Some(base) = base else { continue };
        best.insert(v, base);
        for &w in &succ[v] {
            if inside(w) && state.contains_key(&w) {
                let cand = base + weight(w);
                let e = best.entry(w).or_insert(U512::ZERO);
                *e = (*e).max(cand);
            }
        }
    }
    Ok(best)
}

/// The one loop of the reachable control flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CfgLoop {
    /// Its header block.
    pub header: usize,
    /// The longest path from the header back to it, in blocks.
    pub body: u64,
    /// The control flow without the loop's back edges.
    pub dag: Vec<Vec<usize>>,
}

/// The one loop of the reachable control flow: header, `B` and the graph without back edges.
pub(crate) fn cfg_loop(blocks: &[Vec<I>]) -> Result<CfgLoop, Unsupported> {
    let succ = successors(blocks)?;
    let (mut reach, mut todo) = (BTreeSet::from([0]), vec![0]);
    while let Some(v) = todo.pop() {
        for &w in &succ[v] {
            if reach.insert(w) {
                todo.push(w);
            }
        }
    }
    let loops: Vec<_> = sccs(&succ)
        .into_iter()
        .filter(|c| {
            c.iter().any(|v| reach.contains(v))
                && (c.len() > 1 || c.iter().any(|&v| succ[v].contains(&v)))
        })
        .collect();
    if loops.len() != 1 {
        return unsupported(format!(
            "the final EVM IR has {} loops; the fixed-fuel stage takes exactly one",
            loops.len()
        ));
    }
    let comp = &loops[0];
    let heads: Vec<usize> = comp
        .iter()
        .copied()
        .filter(|&v| v == 0 || reach.iter().any(|u| !comp.contains(u) && succ[*u].contains(&v)))
        .collect();
    if heads.len() != 1 {
        return unsupported(format!(
            "the loop has {} entry blocks; the stage takes one header",
            heads.len()
        ));
    }
    let h = heads[0];
    let dag: Vec<Vec<usize>> = succ
        .iter()
        .enumerate()
        .map(|(u, ws)| ws.iter().copied().filter(|&w| !(w == h && comp.contains(&u))).collect())
        .collect();
    let body = longest(&dag, h, |_| U512::from(1u8), Some(comp))?;
    let mut b = U512::ZERO;
    for &u in comp.iter().filter(|&&u| succ[u].contains(&h)) {
        let Some(&len) = body.get(&u) else {
            return unsupported(format!("the latch bb{u} is not reached from the header"));
        };
        b = b.max(len);
    }
    Ok(CfgLoop { header: h, body: b.to::<u64>(), dag })
}

/// `F = E + M * B + X` over the control flow, and its parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fuel {
    /// The loop's header block.
    pub header: usize,
    /// `B`: the blocks one iteration runs at most.
    pub body: u64,
    /// `X`: the blocks from the header to an end at most.
    pub exit: u64,
    /// `E`: the blocks before the loop at most.
    pub entry: u64,
    /// `F`: the block fuel of the whole run.
    pub fuel: U512,
}

/// `F = E + M * B + X` for `m` iterations at most, and its parts.
pub fn fuel(program: &Program, m: U256) -> Result<Fuel, Unsupported> {
    fuel_of(&blocks(program), m)
}

pub(crate) fn fuel_of(blocks: &[Vec<I>], m: U256) -> Result<Fuel, Unsupported> {
    let CfgLoop { header: h, body: b, dag } = cfg_loop(blocks)?;
    let mb = U512::from(m) * U512::from(b);
    let one = U512::from(1u8);
    let total_paths = longest(&dag, 0, |v| one + if v == h { mb } else { U512::ZERO }, None)?;
    let total = total_paths.values().copied().max().unwrap_or_default();
    let x = longest(&dag, h, |_| one, None)?.values().copied().max().unwrap_or_default();
    let e = total - mb - x;
    Ok(Fuel { header: h, body: b, exit: x.to::<u64>(), entry: e.to::<u64>(), fuel: total })
}

/// What the resource bound decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FuelVerdict {
    /// The loop's runs fit below 2^64 gas.
    Bounded,
    /// They do not.
    OutOfGas,
    /// The loop is outside what the bound covers.
    Unsupported,
}

/// Untrusted resource numbers of one counted loop, which `Verify.Gas.FixedFuel.verdictOf` and
/// the loop resource module re-check. The schema has no document for them: they are the input
/// of [`verdict_line`].
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// The iteration limit, if it is a literal (else `None`, with `limit` saying where it is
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
    /// Why, for any verdict but `Bounded`.
    pub why: Option<String>,
}

/// What the caller knows of the loop from its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopBound {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector, when the bound is restricted to it.
    pub selector: Option<u32>,
    /// Where the limit is read.
    pub limit: Limit,
    /// `M`: the iteration bound (the literal distance, or the limit word type's range).
    pub iterations: U256,
}

/// The gas limit the verdict is taken against.
pub fn gas_limit() -> U512 {
    U512::from(1u8) << 64
}

fn int(v: U512) -> Int {
    v.to_string().parse().expect("a natural number")
}

/// The resource obligation's numbers and verdict for the final EVM IR `stage` of a contract with
/// one loop.
pub fn fixed_fuel(
    stage: &str,
    program: &Program,
    code: &[u8],
    bound: &LoopBound,
) -> Result<FixedFuel, Unsupported> {
    if let Some((b, i)) = asm::outside(program, false) {
        return unsupported(format!(
            "the final EVM IR is outside the loop checker's fragment: block {b}: {i}"
        ));
    }
    let f = fuel(program, bound.iterations)?;
    let inferred =
        asm::infer(program, code, false, None, &BTreeMap::new()).map_err(|e| match e {
            InferError::Unbounded(s) | InferError::Other(s) => Unsupported(s),
        })?;
    let bmax = inferred.cert.costs.iter().copied().max().unwrap_or(0);
    let mem = gas::memory_cost(inferred.top);
    let item = U512::from(gas::ITEM);
    let per_iter = item * U512::from(f.body) * U512::from(bmax);
    let exit_gas = item * (U512::from(f.entry) + U512::from(f.exit)) * U512::from(bmax) + mem;
    let g = item * f.fuel * U512::from(bmax) + mem;
    debug_assert_eq!(g, U512::from(bound.iterations) * per_iter + exit_gas);
    let literal = matches!(bound.limit, Limit::Literal(_));
    // `Kmax`: the largest iteration count whose bound fits in 64 bits, `-1` when none does.
    // NOTE: a loop whose iterations cost nothing fits at any count, which the word range covers.
    let max_iterations = if exit_gas >= gas_limit() {
        "-1".parse().expect("an integer")
    } else if per_iter.is_zero() {
        int(U512::from(U256::MAX))
    } else {
        int((gas_limit() - U512::from(1u8) - exit_gas) / per_iter)
    };
    let verdict = if g < gas_limit() { FuelVerdict::Bounded } else { FuelVerdict::OutOfGas };
    Ok(FixedFuel {
        function: bound.function.clone(),
        selector: bound.selector,
        final_evm_ir: stage.to_string(),
        header: f.header as u32,
        body: f.body,
        exit: f.exit,
        entry: f.entry,
        // NOTE: `fuel` is a u64; a fuel past it (a word-sized limit) saturates.
        fuel: if f.fuel > U512::from(u64::MAX) { u64::MAX } else { f.fuel.to::<u64>() },
        iterations: literal.then(|| int(U512::from(bound.iterations))),
        limit: bound.limit.clone(),
        max_item_cost: bmax,
        memory: int(mem),
        per_iteration_gas: int(per_iter),
        exit_gas: int(exit_gas),
        gas: literal.then(|| int(g)),
        max_iterations,
        verdict,
        why: (verdict != FuelVerdict::Bounded)
            .then(|| format!("the fixed bound {g} is at least 2^64")),
    })
}

/// The verdict line of an obligation: `BOUNDED G: ...` or `REJECTED: resource: out of gas: ...`,
/// or for an unsupported loop `BLOCKED: loop: ...`, and its exit code (0, 1 or 3).
pub fn verdict_line(result: &Result<(FixedFuel, Fuel, U256), Unsupported>) -> (i32, String) {
    match result {
        Err(why) => (3, format!("BLOCKED: loop: {why}")),
        Ok((ob, f, m)) => {
            let item = U512::from(gas::ITEM);
            let g = item * f.fuel * U512::from(ob.max_item_cost)
                + ob.memory.as_str().parse::<U512>().expect("a number");
            if ob.verdict == FuelVerdict::Bounded {
                (
                    0,
                    format!(
                        "BOUNDED {g}: {m} iterations of at most {} blocks, fuel {}",
                        f.body, f.fuel
                    ),
                )
            } else {
                let limit = if matches!(ob.limit, Limit::Literal(_)) { "literal" } else { "word" };
                (
                    1,
                    format!(
                        "REJECTED: resource: out of gas: the fixed bound {g} is at least 2^64 ({m} \
                         iterations, {limit} limit, of at most {} blocks)",
                        f.body
                    ),
                )
            }
        }
    }
}
