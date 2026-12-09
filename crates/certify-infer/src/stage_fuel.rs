//` The block fuel the published statement's gas bound is taken at, as `tools/certify/certify.py`
//` fixed it: the final EVM IR's block count times the square of one more than its call sites,
//` times one more than a bound on the iterations its loops make (`fuel`), with that bound read
//` off the first lowered MIR (`loop_bound`).
//`
//` The Python driver's gas bound (`generic.gas_need`, `shape_gen.py`) is `gasBoundL` of the loop
//` checker's certificate at this fuel. A program without a loop header has no iterations, so its
//` fuel is the loop-free one; a program whose loops run a number of iterations the code fixes
//` (the copy loop of a static array's encoding) has the cut-point route's fixed fuel. Like the
//` rest of this crate the bound is untrusted: Lean checks that the final EVM IR ends within it.
//`
//` `loop_bound` walks each function of the first lowered MIR from its entry with unknown
//` parameters, evaluating the words its branches read: it follows both ways of a branch it cannot
//` decide outside every cycle, and inside a cycle only when at most one way can come back to a
//` cycle and every other way ends in a revert, so each iteration that goes on runs as the words
//` the code fixes say. The most loop-header visits of one run, summed over the functions and
//` times one more than the call sites, is the bound. A loop that runs more than [`VISIT_CAP`]
//` iterations, or a number the code does not fix, is [`Unsupported`].
//`
//` The Python counted call sites and blocks in the stages' Lean text; here they are counted on
//` the stage documents the text is rendered from: a call site is an internal call, an external
//` call effect, or (in EVM IR) a pushed return label. The Python also refused a recursive program
//` and one whose stages are about part of the calls; neither is decided here.

use crate::fuel::Unsupported;
use alloy_primitives::{U256, aliases::U512};
use solar_certify_schema::stage::{
    evm::{self, Op},
    machine::Effect,
    mir::{Block, Function, Inst, Module, Operand, Terminator},
};
use std::collections::{BTreeMap, BTreeSet};

/// The most iterations a loop may run before the walk refuses it.
pub const VISIT_CAP: u64 = 64;

/// The most steps the walk takes, in all and along one path.
pub const STEP_CAP: u64 = 200_000;

/// The call sites of the final EVM IR: pushed return labels and external calls.
pub fn evm_calls(program: &evm::Program) -> u64 {
    program
        .blocks
        .iter()
        .flat_map(|b| &b.instrs)
        .filter(|i| {
            matches!(
                i,
                evm::Instr::PushLabel { .. }
                    | evm::Instr::Effect { effect: Effect::Call { .. }, .. }
            )
        })
        .count() as u64
}

/// The call sites of a lowered MIR module: internal calls and external calls.
pub fn mir_calls(module: &Module) -> u64 {
    module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.insts)
        .filter(|i| {
            matches!(i, Inst::Call { .. } | Inst::Effect { effect: Effect::Call { .. }, .. })
        })
        .count() as u64
}

/// A bound on the blocks a run of the final EVM IR visits: its block count times the square of
/// one more than its call sites, times one more than `iterations`.
pub fn block_fuel(program: &evm::Program, iterations: u64) -> U512 {
    let calls = U512::from(1 + evm_calls(program));
    U512::from(program.blocks.len()) * calls * calls * (U512::from(iterations) + U512::from(1u8))
}

/// A bound on the loop iterations of one run of the first lowered MIR: the most header visits of
/// each function, summed, times one more than the call sites (a callee's loops run again on every
/// call).
pub fn loop_bound(module: &Module) -> Result<u64, Unsupported> {
    let mut total = 0u64;
    for f in &module.functions {
        total += loop_visits(f)?;
    }
    Ok(total * (1 + mir_calls(module)))
}

/// A block's successors, in the order the walk visits them: a jump's target, a branch's two, a
/// switch's default and then its cases.
fn successors(term: &Terminator) -> Vec<u32> {
    match term {
        Terminator::Jump { target } => vec![*target],
        Terminator::Branch { yes, no, .. } => vec![*yes, *no],
        Terminator::Switch { default, cases, .. } => {
            std::iter::once(*default).chain(cases.iter().map(|(_, t)| *t)).collect()
        }
        _ => Vec::new(),
    }
}

/// The loop headers of a function (targets of back edges of a depth-first walk from block 0) and
/// each block's successors among its blocks.
fn headers(f: &Function) -> (BTreeSet<usize>, Vec<Vec<usize>>) {
    let n = f.blocks.len();
    let succ: Vec<Vec<usize>> = f
        .blocks
        .iter()
        .map(|b| successors(&b.term).into_iter().map(|s| s as usize).filter(|&s| s < n).collect())
        .collect();
    let mut heads = BTreeSet::new();
    if n == 0 {
        return (heads, succ);
    }
    // NOTE: 0 is unseen, 1 on the walk's stack and 2 done. The walk is iterative, so that a deep
    // function cannot exhaust the stack, and visits the successors in order as a recursive one.
    let mut color = vec![0u8; n];
    let mut stack = vec![(0usize, 0usize)];
    color[0] = 1;
    while let Some((b, next)) = stack.last_mut() {
        let b = *b;
        if let Some(&s) = succ[b].get(*next) {
            *next += 1;
            match color[s] {
                1 => {
                    heads.insert(s);
                }
                0 => {
                    color[s] = 1;
                    stack.push((s, 0));
                }
                _ => {}
            }
        } else {
            color[b] = 2;
            stack.pop();
        }
    }
    (heads, succ)
}

/// The blocks on a cycle of the control flow.
fn cyclic_blocks(succ: &[Vec<usize>]) -> BTreeSet<usize> {
    (0..succ.len())
        .filter(|&b| {
            let mut seen = BTreeSet::new();
            let mut work = succ[b].clone();
            while let Some(n) = work.pop() {
                if n == b {
                    return true;
                }
                if seen.insert(n) {
                    work.extend(&succ[n]);
                }
            }
            false
        })
        .collect()
}

/// Whether a path leads from `start` to a block of `targets`.
fn reaches(succ: &[Vec<usize>], start: usize, targets: &BTreeSet<usize>) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![start];
    while let Some(n) = work.pop() {
        if targets.contains(&n) {
            return true;
        }
        if seen.insert(n) {
            work.extend(&succ[n]);
        }
    }
    false
}

/// Whether every run from `start` ends in a revert: every block it reaches without a successor
/// ends with `revert` or `invalid` (a checked operation's panic, a failed require).
fn reverts_only(blocks: &[Block], succ: &[Vec<usize>], start: usize) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![start];
    while let Some(n) = work.pop() {
        if !seen.insert(n) {
            continue;
        }
        if succ[n].is_empty()
            && !matches!(blocks[n].term, Terminator::Revert { .. } | Terminator::Invalid)
        {
            return false;
        }
        work.extend(&succ[n]);
    }
    true
}

type Env = BTreeMap<u32, U256>;

/// An operand's word when it is known: a constant, or a value the walk evaluated.
fn operand(op: &Operand, env: &Env) -> Option<U256> {
    match op {
        Operand::Const { word } => Some(word.0),
        Operand::Value { id } => env.get(id).copied(),
    }
}

/// A pure word operation the walk evaluates, on its known operands.
fn pure(op: &Op, args: &[U256]) -> Option<U256> {
    let bit = |b: bool| U256::from(b as u8);
    let shift = |a: U256| (a < U256::from(256)).then(|| a.to::<usize>());
    Some(match (op, args) {
        (Op::Add, &[a, b]) => a.wrapping_add(b),
        (Op::Sub, &[a, b]) => a.wrapping_sub(b),
        (Op::Mul, &[a, b]) => a.wrapping_mul(b),
        (Op::Div, &[a, b]) => a.checked_div(b).unwrap_or_default(),
        (Op::Mod, &[a, b]) => a.checked_rem(b).unwrap_or_default(),
        (Op::Lt, &[a, b]) => bit(a < b),
        (Op::Gt, &[a, b]) => bit(a > b),
        (Op::Eq, &[a, b]) => bit(a == b),
        (Op::And, &[a, b]) => a & b,
        (Op::Or, &[a, b]) => a | b,
        (Op::Xor, &[a, b]) => a ^ b,
        (Op::Shl, &[a, b]) => shift(a).map_or(U256::ZERO, |s| b << s),
        (Op::Shr, &[a, b]) => shift(a).map_or(U256::ZERO, |s| b >> s),
        (Op::Iszero, &[a]) => bit(a.is_zero()),
        (Op::Not, &[a]) => !a,
        _ => return None,
    })
}

/// The values an instruction defines.
fn defs(inst: &Inst) -> Vec<u32> {
    match inst {
        Inst::Pure { dst, .. }
        | Inst::Ne { dst, .. }
        | Inst::Word { dst, .. }
        | Inst::Low { dst, .. }
        | Inst::Select { dst, .. }
        | Inst::HeapFloor { dst, .. }
        | Inst::Alloc { dst, .. } => vec![*dst],
        Inst::Effect { dst, .. } => dst.iter().copied().collect(),
        Inst::Call { dst, extras, .. } => {
            dst.iter().chain(extras.iter().flatten()).copied().collect()
        }
        Inst::Assume { .. } => Vec::new(),
    }
}

/// Evaluates one instruction on the known words: a pure word operation on known operands binds
/// its result, every other definition forgets its destination.
fn step(inst: &Inst, env: &mut Env) {
    let known = match inst {
        Inst::Pure { dst, op, args } => args
            .iter()
            .map(|a| operand(a, env))
            .collect::<Option<Vec<_>>>()
            .and_then(|args| pure(op, &args))
            .map(|v| (*dst, v)),
        Inst::Ne { dst, a, b } => match (operand(a, env), operand(b, env)) {
            (Some(a), Some(b)) => Some((*dst, U256::from((a != b) as u8))),
            _ => None,
        },
        Inst::Word { dst, arg } => operand(arg, env).map(|v| (*dst, v)),
        _ => None,
    };
    if let Some((dst, v)) = known {
        env.insert(dst, v);
    } else {
        for d in defs(inst) {
            env.remove(&d);
        }
    }
}

/// The most loop-header visits one run of `f` makes, from its entry with unknown parameters.
pub fn loop_visits(f: &Function) -> Result<u64, Unsupported> {
    let blocks = &f.blocks;
    let (heads, succ) = headers(f);
    if heads.is_empty() {
        return Ok(0);
    }
    let cyclic = cyclic_blocks(&succ);
    let name = &f.name;
    let mut steps = 0u64;
    let mut best = 0u64;
    let mut work: Vec<(usize, Option<usize>, Env, u64, u64)> = vec![(0, None, Env::new(), 0, 0)];
    while let Some((mut b, mut pred, mut env, mut visits, mut length)) = work.pop() {
        loop {
            steps += 1;
            length += 1;
            if steps > STEP_CAP || length > STEP_CAP {
                return Err(Unsupported(format!(
                    "@{name}: the loop walk exceeds {STEP_CAP} steps"
                )));
            }
            let block = &blocks[b];
            // The phis bind together, each from the operand of the edge taken.
            let bound: Vec<(u32, Option<U256>)> = block
                .phis
                .iter()
                .map(|(dst, incoming)| {
                    let op = incoming.iter().find(|(p, _)| Some(*p as usize) == pred);
                    (*dst, op.and_then(|(_, op)| operand(op, &env)))
                })
                .collect();
            for (dst, v) in bound {
                match v {
                    Some(v) => env.insert(dst, v),
                    None => env.remove(&dst),
                };
            }
            if heads.contains(&b) {
                visits += 1;
                if visits > VISIT_CAP {
                    return Err(Unsupported(format!(
                        "@{name}: a loop through bb{b} runs more than {VISIT_CAP} iterations, or a number the code does not fix"
                    )));
                }
            }
            for inst in &block.insts {
                step(inst, &mut env);
            }
            let next = &succ[b];
            if next.is_empty() {
                best = best.max(visits);
                break;
            }
            match &block.term {
                Terminator::Jump { .. } => {
                    (pred, b) = (Some(b), next[0]);
                    continue;
                }
                Terminator::Branch { condition, yes, no } => {
                    if let Some(c) = operand(condition, &env) {
                        let to = if c.is_zero() { *no } else { *yes } as usize;
                        if to >= blocks.len() {
                            return Err(Unsupported(format!(
                                "@{name}: bb{b} branches to bb{to}, which the function does not have"
                            )));
                        }
                        (pred, b) = (Some(b), to);
                        continue;
                    }
                }
                _ => {}
            }
            let back = next.iter().filter(|&&s| reaches(&succ, s, &cyclic)).count();
            let ends =
                next.iter().all(|&s| reaches(&succ, s, &cyclic) || reverts_only(blocks, &succ, s));
            if cyclic.contains(&b) && !(back <= 1 && ends) {
                return Err(Unsupported(format!(
                    "@{name}: bb{b} branches on a word the code does not fix, inside a loop"
                )));
            }
            for &s in next {
                work.push((s, Some(b), env.clone(), visits, length));
            }
            break;
        }
    }
    Ok(best)
}
