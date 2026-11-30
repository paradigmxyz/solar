//! Negative controls: meaning-changing edits of a run's stage documents, each of which the proofs
//! must refuse.
//!
//! Each [`Mutation`] finds its site in a [`Stage`] the way the text edits of
//! `tools/certify/negative.sh` find theirs in the exported artifacts, and edits the typed program
//! there: an opcode for another, a constant or a key moved by one, a check, a log or a hash
//! dropped, a branch taken the other way, a jump table's entries swapped. A stage without the
//! code a mutation needs has no site for it ([`EditError::NoSite`]), which a run counts as a skip.
//! [`write_mutant`] writes the edited stage beside the original, with an edited stage manifest,
//! and returns the [`CertifyRequest`] of the mutant, whose `negative` names the mutation and the
//! class of refusal it must get. The classes are data: `negatives.json` ([`Table`]) maps every
//! mutation id to its expected class.

use crate::{Error, Result, util};
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use solar_certify_schema::{
    Body, Envelope, Kind, Word,
    manifest::StageManifest,
    request::{CertifyRequest, Negative},
    stage::{
        Program, Stage,
        evm::{self, Instr, MemoryOp, Op},
        machine::{self, CallKind, Effect},
        mir,
    },
};
use std::{collections::BTreeMap, fmt, path::Path};

/// One meaning-changing edit of a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Mutation {
    /// EVM IR: the first `add` as `sub`.
    AddSub,
    /// EVM IR: the key `N` the first `sstore` pushes as `N + 1`.
    SstoreKey,
    /// EVM IR: the call value check dropped: the `jumpi` after `callvalue` pops its condition.
    NoCallvalueCheck,
    /// EVM IR: the jump to the `Panic(0x11)` block of the overflow check pops its condition.
    NoOverflowCheck,
    /// EVM IR: the first log dropped: its operands popped.
    NoLog,
    /// EVM IR: the first `keccak256` as an `add` of its offset and size.
    NoKeccak,
    /// EVM IR: the first log's signature topic (the last 32-byte push before it) plus one.
    LogTopic,
    /// EVM IR: the first log's data offset `N` as `N + 32`.
    LogOffset,
    /// EVM IR: the key the first hash reads at offset 0 plus one.
    MappingKey,
    /// EVM IR: the slot `N` the first hash reads at offset 32 as `N + 1`.
    MappingSlot,
    /// EVM IR: the inner key of the first nested mapping read plus one.
    NestedMappingKey,
    /// EVM IR: the two topics under the signature of the first log of three or more topics
    /// swapped.
    LogSwapTopics,
    /// EVM IR: the first revert on a word read from storage dropped.
    NoStorageCheck,
    /// EVM IR: the first branch on the all-ones word (`not; iszero; jumpi`) dropped.
    NoAllOnesBranch,
    /// EVM IR: the first `mul` as `add`.
    MulAdd,
    /// EVM IR: the first range test of a narrow product (`push 2^k - 1; dup n; gt`) as `push 0`.
    NoNarrowCheck,
    /// EVM IR: the first external call, a static call as a delegate call or the other way round.
    CallKind,
    /// EVM IR: the check of the first external call's success dropped.
    NoCallCheck,
    /// EVM IR: the first jump table's first two entries swapped.
    JumpTable,
    /// EVM IR: in the first block on a cycle, its first `add` as `sub`.
    LoopAddSub,
    /// EVM IR: in the first block on a cycle, its first conditional jump's test inverted.
    LoopExit,
    /// MIR, against the pass's input: the first branch it wrote taken the other way, else the
    /// first jump it wrote in place of a branch sent to the branch's other target, else its first
    /// calldata read at the next word, else its first constant plus one.
    MirWrote,
    /// MIR, against the pass's input: its first cast of a value as the constant 1 (0 for a
    /// constant 1), else its first select with its arms swapped.
    MirCast,
    /// MIR, against the pass's input: the first two-input phi it added with its inputs swapped.
    MirPhi,
    /// MIR, against the pass's input: the first pure operation it added as another one.
    MirOp,
    /// MIR: the values of the first return of several words in reverse order.
    MirSwapResults,
    /// MIR: the first further result a call binds left unbound.
    MirUnboundResult,
}

impl Mutation {
    /// Every mutation, in the order a run tries them.
    pub const ALL: &[Self] = &[
        Self::AddSub,
        Self::SstoreKey,
        Self::NoCallvalueCheck,
        Self::NoOverflowCheck,
        Self::NoLog,
        Self::NoKeccak,
        Self::LogTopic,
        Self::LogOffset,
        Self::MappingKey,
        Self::MappingSlot,
        Self::NestedMappingKey,
        Self::LogSwapTopics,
        Self::NoStorageCheck,
        Self::NoAllOnesBranch,
        Self::MulAdd,
        Self::NoNarrowCheck,
        Self::CallKind,
        Self::NoCallCheck,
        Self::JumpTable,
        Self::LoopAddSub,
        Self::LoopExit,
        Self::MirWrote,
        Self::MirCast,
        Self::MirPhi,
        Self::MirOp,
        Self::MirSwapResults,
        Self::MirUnboundResult,
    ];

    /// The mutation's id in the mutant table.
    pub const fn id(self) -> &'static str {
        match self {
            Self::AddSub => "evm-add-sub",
            Self::SstoreKey => "evm-sstore-key",
            Self::NoCallvalueCheck => "evm-no-callvalue-check",
            Self::NoOverflowCheck => "evm-no-overflow-check",
            Self::NoLog => "evm-no-log",
            Self::NoKeccak => "evm-no-keccak",
            Self::LogTopic => "evm-log-topic",
            Self::LogOffset => "evm-log-offset",
            Self::MappingKey => "evm-mapping-key",
            Self::MappingSlot => "evm-mapping-slot",
            Self::NestedMappingKey => "evm-nested-mapping-key",
            Self::LogSwapTopics => "evm-log-swap-topics",
            Self::NoStorageCheck => "evm-no-storage-check",
            Self::NoAllOnesBranch => "evm-no-all-ones-branch",
            Self::MulAdd => "evm-mul-add",
            Self::NoNarrowCheck => "evm-no-narrow-check",
            Self::CallKind => "evm-call-kind",
            Self::NoCallCheck => "evm-no-call-check",
            Self::JumpTable => "evm-jump-table",
            Self::LoopAddSub => "evm-loop-add-sub",
            Self::LoopExit => "evm-loop-exit",
            Self::MirWrote => "mir-wrote",
            Self::MirCast => "mir-wrote-cast",
            Self::MirPhi => "mir-wrote-phi",
            Self::MirOp => "mir-wrote-op",
            Self::MirSwapResults => "mir-swap-results",
            Self::MirUnboundResult => "mir-unbound-result",
        }
    }

    /// The mutation of an id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|m| m.id() == id)
    }

    /// Whether it edits lowered MIR (otherwise scheduled or later EVM IR).
    pub const fn is_mir(self) -> bool {
        matches!(
            self,
            Self::MirWrote
                | Self::MirCast
                | Self::MirPhi
                | Self::MirOp
                | Self::MirSwapResults
                | Self::MirUnboundResult
        )
    }

    /// Whether it needs the pass's input stage: it edits only what the pass wrote.
    pub const fn needs_input(self) -> bool {
        matches!(self, Self::MirWrote | Self::MirCast | Self::MirPhi | Self::MirOp)
    }

    /// Applies the mutation to `stage`, whose pass read `input` (needed by [`Self::needs_input`]),
    /// and returns the edited stage.
    pub fn apply(self, stage: &Stage, input: Option<&Stage>) -> Result<Stage, EditError> {
        let mut out = stage.clone();
        match &mut out.program {
            Program::Sched(p) | Program::Evm(p) if !self.is_mir() => edit_evm(self, p)?,
            Program::Mir(m) if self.is_mir() => {
                let before = if self.needs_input() {
                    match input.map(|s| &s.program) {
                        Some(Program::Mir(b)) => Some(b),
                        Some(_) => {
                            return Err(EditError::WrongKind { mutation: self, kind: "mir" });
                        }
                        None => return Err(EditError::NeedsInput(self)),
                    }
                } else {
                    None
                };
                edit_mir(self, m, before)?
            }
            p => return Err(EditError::WrongKind { mutation: self, kind: p.kind() }),
        }
        Ok(out)
    }
}

impl fmt::Display for Mutation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Why a mutation could not be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The stage has no code the mutation edits.
    NoSite(Mutation),
    /// The mutation does not edit stages of this kind.
    WrongKind {
        /// The mutation.
        mutation: Mutation,
        /// The stage's kind (`mir`, `sched`, `evm`).
        kind: &'static str,
    },
    /// The mutation edits what a pass wrote, and needs the pass's input.
    NeedsInput(Mutation),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSite(m) => write!(f, "{m}: the stage has no such code"),
            Self::WrongKind { mutation, kind } => {
                write!(f, "{mutation}: does not edit a {kind} stage")
            }
            Self::NeedsInput(m) => write!(f, "{m}: needs the pass's input stage"),
        }
    }
}

impl std::error::Error for EditError {}

impl From<EditError> for Error {
    fn from(e: EditError) -> Self {
        Self::Other(e.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// EVM IR.

fn push(value: Word) -> Instr {
    stack(Op::Push { value })
}

fn stack(op: Op) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op } }
}

fn pushed(i: &Instr) -> Option<Word> {
    match i {
        Instr::Op { op: MemoryOp::Stack { op: Op::Push { value } } } => Some(*value),
        _ => None,
    }
}

fn is_push(i: &Instr, n: u64) -> bool {
    pushed(i) == Some(Word::from_u64(n))
}

fn is_stack(i: &Instr, want: &Op) -> bool {
    matches!(i, Instr::Op { op: MemoryOp::Stack { op } } if op == want)
}

fn is_effect(i: &Instr, pred: impl Fn(&Effect, u32) -> bool) -> bool {
    matches!(i, Instr::Effect { effect, arity } if pred(effect, *arity))
}

fn is_keccak(i: &Instr) -> bool {
    is_effect(i, |e, a| *e == Effect::Keccak256 && a == 2)
}

fn is_log(i: &Instr) -> bool {
    is_effect(i, |e, _| matches!(e, Effect::Log { .. }))
}

fn plus(w: Word, n: u64) -> Word {
    Word(w.0.wrapping_add(U256::from(n)))
}

/// A push of a full 32-byte word (an event signature), as the artifact writes it with 64 digits.
fn is_wide(w: Word) -> bool {
    w.0 >= U256::from(1u8) << 252
}

/// Every instruction's position, in program order.
fn positions(p: &evm::Program) -> Vec<(usize, usize)> {
    p.blocks
        .iter()
        .enumerate()
        .flat_map(|(b, bl)| (0..bl.instrs.len()).map(move |i| (b, i)))
        .collect()
}

/// The first position in program order where `window` holds of the block's instructions from it.
fn find(p: &evm::Program, window: impl Fn(&[Instr], usize) -> bool) -> Option<(usize, usize)> {
    positions(p).into_iter().find(|&(b, i)| window(&p.blocks[b].instrs, i))
}

fn at(instrs: &[Instr], i: usize) -> Option<&Instr> {
    instrs.get(i)
}

fn edit_evm(m: Mutation, p: &mut evm::Program) -> Result<(), EditError> {
    let none = EditError::NoSite(m);
    let pop = stack(Op::Pop);
    match m {
        Mutation::AddSub | Mutation::MulAdd => {
            let (from, to) =
                if m == Mutation::AddSub { (Op::Add, Op::Sub) } else { (Op::Mul, Op::Add) };
            let (b, i) = find(p, |s, i| is_stack(&s[i], &from)).ok_or(none)?;
            p.blocks[b].instrs[i] = stack(to);
        }
        Mutation::SstoreKey => {
            let (b, i) = find(p, |s, i| {
                pushed(&s[i]).is_some()
                    && at(s, i + 1)
                        .is_some_and(|n| is_effect(n, |e, a| *e == Effect::Sstore && a == 2))
            })
            .ok_or(none)?;
            let w = pushed(&p.blocks[b].instrs[i]).ok_or(none)?;
            p.blocks[b].instrs[i] = push(plus(w, 1));
        }
        Mutation::NoCallvalueCheck => {
            let (b, i) = find(p, |s, i| {
                is_effect(&s[i], |e, a| *e == Effect::Callvalue && a == 0)
                    && matches!(at(s, i + 1), Some(Instr::Jumpi { .. }))
            })
            .ok_or(none)?;
            p.blocks[b].instrs[i + 1] = pop;
        }
        Mutation::NoOverflowCheck => {
            let panic = p
                .blocks
                .iter()
                .position(|bl| {
                    bl.instrs.iter().any(|i| is_push(i, 17))
                        && bl.instrs.iter().any(|i| is_push(i, 0x4e487b71))
                })
                .ok_or(none)?;
            let (b, i) =
                find(p, |s, i| matches!(s[i], Instr::Jumpi { target } if target as usize == panic))
                    .ok_or(none)?;
            p.blocks[b].instrs[i] = pop;
        }
        Mutation::NoLog => {
            let (b, i) = find(p, |s, i| is_log(&s[i])).ok_or(none)?;
            let Instr::Effect { arity, .. } = p.blocks[b].instrs[i] else { return Err(none) };
            p.blocks[b].instrs.splice(i..=i, (0..arity).map(|_| pop.clone()));
        }
        Mutation::NoKeccak => {
            let (b, i) = find(p, |s, i| is_keccak(&s[i])).ok_or(none)?;
            p.blocks[b].instrs[i] = stack(Op::Add);
        }
        Mutation::LogTopic => {
            let all = positions(p);
            let log = all.iter().position(|&(b, i)| is_log(&p.blocks[b].instrs[i])).ok_or(none)?;
            let (b, i) = all[..log]
                .iter()
                .rev()
                .copied()
                .find(|&(b, i)| pushed(&p.blocks[b].instrs[i]).is_some_and(is_wide))
                .ok_or(none)?;
            let w = pushed(&p.blocks[b].instrs[i]).ok_or(none)?;
            p.blocks[b].instrs[i] = push(plus(w, 1));
        }
        Mutation::LogOffset => {
            let (b, i) =
                find(p, |s, i| pushed(&s[i]).is_some() && at(s, i + 1).is_some_and(is_log))
                    .ok_or(none)?;
            let w = pushed(&p.blocks[b].instrs[i]).ok_or(none)?;
            p.blocks[b].instrs[i] = push(plus(w, 32));
        }
        Mutation::MappingKey | Mutation::MappingSlot => {
            let all = positions(p);
            let k = all.iter().position(|&(b, i)| is_keccak(&p.blocks[b].instrs[i])).ok_or(none)?;
            let before = all[..k].iter().rev().copied();
            if m == Mutation::MappingKey {
                let (b, i) = before
                    .clone()
                    .find(|&(b, i)| {
                        let s = &p.blocks[b].instrs;
                        is_push(&s[i], 0)
                            && matches!(at(s, i + 1), Some(Instr::Op { op: MemoryOp::Store }))
                    })
                    .ok_or(none)?;
                p.blocks[b].instrs.splice(i..i, [push(Word::from_u64(1)), stack(Op::Add)]);
            } else {
                let (b, i) = before
                    .clone()
                    .find(|&(b, i)| {
                        let s = &p.blocks[b].instrs;
                        pushed(&s[i]).is_some()
                            && at(s, i + 1).is_some_and(|n| is_push(n, 32))
                            && matches!(at(s, i + 2), Some(Instr::Op { op: MemoryOp::Store }))
                    })
                    .ok_or(none)?;
                let w = pushed(&p.blocks[b].instrs[i]).ok_or(none)?;
                p.blocks[b].instrs[i] = push(plus(w, 1));
            }
        }
        Mutation::NestedMappingKey => {
            let store = |i: Option<&Instr>| matches!(i, Some(Instr::Op { op: MemoryOp::Store }));
            let pushes = |i: Option<&Instr>, n| i.is_some_and(|i| is_push(i, n));
            let inner = |s: &[Instr], j: usize| {
                pushes(at(s, j), 0)
                    && store(at(s, j + 1))
                    && pushes(at(s, j + 2), 32)
                    && store(at(s, j + 3))
                    && pushes(at(s, j + 4), 64)
                    && pushes(at(s, j + 5), 0)
                    && at(s, j + 6).is_some_and(is_keccak)
            };
            let (b, j) = positions(p)
                .into_iter()
                .filter(|&(b, i)| is_keccak(&p.blocks[b].instrs[i]))
                .find_map(|(b, i)| {
                    (i + 1..=i + 5).find(|&j| inner(&p.blocks[b].instrs, j)).map(|j| (b, j))
                })
                .ok_or(none)?;
            p.blocks[b].instrs.splice(j..j, [push(Word::from_u64(1)), stack(Op::Add)]);
        }
        Mutation::LogSwapTopics => {
            let (b, i) = find(p, |s, i| {
                pushed(&s[i]).is_some_and(is_wide)
                    && at(s, i + 1).and_then(pushed).is_some()
                    && at(s, i + 2).and_then(pushed).is_some()
                    && at(s, i + 3).is_some_and(|n| {
                        is_effect(n, |e, _| matches!(e, Effect::Log { topics: 3 | 4 }))
                    })
            })
            .ok_or(none)?;
            p.blocks[b].instrs.insert(i, stack(Op::Swap { index: 0 }));
        }
        Mutation::NoStorageCheck => {
            let empty: Vec<usize> = p
                .blocks
                .iter()
                .enumerate()
                .filter(|(_, bl)| match bl.instrs.as_slice() {
                    [a, b, Instr::Revert] => {
                        is_push(a, 0) && (is_push(b, 0) || is_stack(b, &Op::Dup { index: 0 }))
                    }
                    _ => false,
                })
                .map(|(i, _)| i)
                .collect();
            let is_stack_op = |i: &Instr| matches!(i, Instr::Op { op: MemoryOp::Stack { .. } });
            let (b, j) = positions(p)
                .into_iter()
                .filter(|&(b, i)| {
                    is_effect(&p.blocks[b].instrs[i], |e, a| *e == Effect::Sload && a == 1)
                })
                .find_map(|(b, i)| {
                    let s = &p.blocks[b].instrs;
                    (0..=2).find_map(|k| {
                        let ops = s.get(i + 1..i + 1 + k)?;
                        let jump = matches!(at(s, i + 1 + k), Some(Instr::Jumpi { target }) if empty.contains(&(*target as usize)));
                        (ops.iter().all(is_stack_op) && jump).then_some((b, i + 1 + k))
                    })
                })
                .ok_or(none)?;
            p.blocks[b].instrs[j] = pop;
        }
        Mutation::NoAllOnesBranch => {
            let (b, i) = find(p, |s, i| {
                is_stack(&s[i], &Op::Not)
                    && at(s, i + 1).is_some_and(|n| is_stack(n, &Op::Iszero))
                    && matches!(at(s, i + 2), Some(Instr::Jumpi { .. }))
            })
            .ok_or(none)?;
            p.blocks[b].instrs[i + 2] = pop;
        }
        Mutation::NoNarrowCheck => {
            let mask =
                |w: Word| (1..31).any(|k| w.0 == (U256::from(1u8) << (8 * k)) - U256::from(1u8));
            let (b, i) = find(p, |s, i| {
                pushed(&s[i]).is_some_and(mask)
                    && matches!(
                        at(s, i + 1),
                        Some(Instr::Op { op: MemoryOp::Stack { op: Op::Dup { .. } } })
                    )
                    && at(s, i + 2).is_some_and(|n| is_stack(n, &Op::Gt))
            })
            .ok_or(none)?;
            p.blocks[b].instrs.splice(i..i + 3, [push(Word::from_u64(0))]);
        }
        Mutation::CallKind => {
            let (b, i) = find(p, |s, i| is_effect(&s[i], |e, _| matches!(e, Effect::Call { .. })))
                .ok_or(none)?;
            let Instr::Effect { effect: Effect::Call { kind }, .. } = &mut p.blocks[b].instrs[i]
            else {
                return Err(none);
            };
            *kind = match kind {
                CallKind::Staticcall => CallKind::Delegatecall,
                CallKind::Delegatecall => CallKind::Staticcall,
                _ => return Err(none),
            };
        }
        Mutation::NoCallCheck => {
            let (b, i) = find(p, |s, i| {
                is_effect(&s[i], |e, _| matches!(e, Effect::Call { .. }))
                    && at(s, i + 1).is_some_and(|n| is_stack(n, &Op::Iszero))
                    && matches!(at(s, i + 2), Some(Instr::Jumpi { .. }))
            })
            .ok_or(none)?;
            p.blocks[b].instrs[i + 2] = pop;
        }
        Mutation::JumpTable => {
            let (b, i) = find(p, |s, i| matches!(s[i], Instr::JumpTable { .. })).ok_or(none)?;
            let Instr::JumpTable { targets } = &mut p.blocks[b].instrs[i] else { return Err(none) };
            if targets.len() < 2 || targets[0] == targets[1] {
                return Err(none);
            }
            targets.swap(0, 1);
        }
        Mutation::LoopAddSub | Mutation::LoopExit => {
            let looping = on_cycle(p);
            let want = |i: &Instr| {
                if m == Mutation::LoopAddSub {
                    is_stack(i, &Op::Add)
                } else {
                    matches!(i, Instr::Jumpi { .. })
                }
            };
            let (b, i) = looping
                .into_iter()
                .find_map(|b| p.blocks[b].instrs.iter().position(want).map(|i| (b, i)))
                .ok_or(none)?;
            if m == Mutation::LoopAddSub {
                p.blocks[b].instrs[i] = stack(Op::Sub);
            } else {
                p.blocks[b].instrs.insert(i, stack(Op::Iszero));
            }
        }
        _ => return Err(EditError::WrongKind { mutation: m, kind: "evm" }),
    }
    Ok(())
}

/// The blocks on a cycle of the program's control flow, by position. A block's successors are
/// its jump, branch and table targets, the labels it pushes (where a dynamic jump returns), and
/// the next block when it does not end in a jump or a halt.
pub fn on_cycle(p: &evm::Program) -> Vec<usize> {
    let n = p.blocks.len();
    let succ: Vec<Vec<usize>> = p
        .blocks
        .iter()
        .enumerate()
        .map(|(b, bl)| {
            let mut s: Vec<usize> = Vec::new();
            for i in &bl.instrs {
                match i {
                    Instr::Jump { target }
                    | Instr::Jumpi { target }
                    | Instr::PushLabel { target } => s.push(*target as usize),
                    Instr::JumpTable { targets } => s.extend(targets.iter().map(|t| *t as usize)),
                    _ => {}
                }
            }
            let ends = matches!(
                bl.instrs.last(),
                Some(
                    Instr::Jump { .. }
                        | Instr::JumpDyn
                        | Instr::JumpTable { .. }
                        | Instr::Stop
                        | Instr::Ret
                        | Instr::Revert
                        | Instr::Invalid
                )
            );
            if !ends && b + 1 < n {
                s.push(b + 1);
            }
            s.retain(|t| *t < n);
            s
        })
        .collect();
    (0..n)
        .filter(|&start| {
            let mut seen = vec![false; n];
            let mut todo = succ[start].clone();
            while let Some(b) = todo.pop() {
                if b == start {
                    return true;
                }
                if !std::mem::replace(&mut seen[b], true) {
                    todo.extend(&succ[b]);
                }
            }
            false
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// MIR.

/// A place in a MIR module the edits address: a phi, an instruction or a terminator of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Site {
    Phi(usize, usize, usize),
    Inst(usize, usize, usize),
    Term(usize, usize),
}

/// The longest common subsequence of `a` and `b`: for each item of `b`, whether it is in it.
fn matched<T: PartialEq>(a: &[T], b: &[T]) -> Vec<bool> {
    let (n, m) = (a.len(), b.len());
    let mut t = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    let mut out = vec![false; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out[j] = true;
            i += 1;
            j += 1;
        } else if t[i + 1][j] >= t[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// What a pass wrote: the sites of `after` that `before` does not have at the same place of the
/// same block (`fresh` false), or that the same block of `before` does not have anywhere
/// (`fresh` true), in the order the module lists them.
fn written(before: &mir::Module, after: &mir::Module, fresh: bool) -> Vec<Site> {
    let mut out = Vec::new();
    for (f, func) in after.functions.iter().enumerate() {
        for (b, block) in func.blocks.iter().enumerate() {
            let old = before.functions.get(f).and_then(|g| g.blocks.get(b));
            let phis = match old {
                Some(o) if fresh => block.phis.iter().map(|p| !o.phis.contains(p)).collect(),
                Some(o) => matched(&o.phis, &block.phis).into_iter().map(|k| !k).collect(),
                None => vec![true; block.phis.len()],
            };
            let insts = match old {
                Some(o) if fresh => block.insts.iter().map(|i| !o.insts.contains(i)).collect(),
                Some(o) => matched(&o.insts, &block.insts).into_iter().map(|k| !k).collect(),
                None => vec![true; block.insts.len()],
            };
            out.extend(
                phis.iter().enumerate().filter(|(_, w)| **w).map(|(i, _)| Site::Phi(f, b, i)),
            );
            let insts: Vec<bool> = insts;
            out.extend(
                insts.iter().enumerate().filter(|(_, w)| **w).map(|(i, _)| Site::Inst(f, b, i)),
            );
            if old.is_none_or(|o| o.term != block.term) {
                out.push(Site::Term(f, b));
            }
        }
    }
    out
}

fn block_mut(m: &mut mir::Module, f: usize, b: usize) -> &mut mir::Block {
    &mut m.functions[f].blocks[b]
}

/// The operands of a site, in the order the artifact writes them.
fn operands(m: &mut mir::Module, site: Site) -> Vec<&mut mir::Operand> {
    use mir::{Inst, Terminator as T};
    match site {
        Site::Phi(f, b, i) => block_mut(m, f, b).phis[i].1.iter_mut().map(|(_, o)| o).collect(),
        Site::Inst(f, b, i) => match &mut block_mut(m, f, b).insts[i] {
            Inst::Pure { args, .. }
            | Inst::Effect { args, .. }
            | Inst::Assume { args, .. }
            | Inst::Call { args, .. } => args.iter_mut().collect(),
            Inst::Ne { a, b, .. } => vec![a, b],
            Inst::Word { arg, .. } | Inst::Low { arg, .. } => vec![arg],
            Inst::Select { condition, yes, no, .. } => vec![condition, yes, no],
            Inst::HeapFloor { .. } | Inst::Alloc { .. } => Vec::new(),
        },
        Site::Term(f, b) => match &mut block_mut(m, f, b).term {
            T::Branch { condition, .. } => vec![condition],
            T::Ret { offset, size } | T::Revert { offset, size } => vec![offset, size],
            T::Switch { key, cases, .. } => {
                std::iter::once(key).chain(cases.iter_mut().map(|(o, _)| o)).collect()
            }
            T::TailCall { args, .. } => args.iter_mut().collect(),
            T::Leave { values } => values.iter_mut().collect(),
            T::Jump { .. } | T::Stop | T::Invalid => Vec::new(),
        },
    }
}

fn konst(n: u64) -> mir::Operand {
    mir::Operand::Const { word: Word::from_u64(n) }
}

fn other_op(op: &Op) -> Option<Op> {
    Some(match op {
        Op::Xor => Op::And,
        Op::And => Op::Or,
        Op::Or => Op::Xor,
        Op::Add => Op::Sub,
        Op::Sub => Op::Add,
        Op::Mul => Op::Add,
        Op::Lt => Op::Gt,
        Op::Gt => Op::Lt,
        Op::Slt => Op::Sgt,
        Op::Sgt => Op::Slt,
        Op::Shl => Op::Shr,
        Op::Shr => Op::Shl,
        _ => return None,
    })
}

fn edit_mir(
    mutation: Mutation,
    m: &mut mir::Module,
    before: Option<&mir::Module>,
) -> Result<(), EditError> {
    use mir::{Inst, Operand, Terminator as T};
    let none = EditError::NoSite(mutation);
    let input = || before.ok_or(EditError::NeedsInput(mutation));
    match mutation {
        Mutation::MirWrote => {
            let before = input()?;
            let wrote = written(before, m, false);
            // The first branch it wrote taken the other way.
            for &s in &wrote {
                if let Site::Term(f, b) = s
                    && let T::Branch { yes, no, .. } = &mut block_mut(m, f, b).term
                    && yes != no
                {
                    std::mem::swap(yes, no);
                    return Ok(());
                }
            }
            // A jump in place of a branch of its input, sent to the branch's other target.
            for &s in &wrote {
                if let Site::Term(f, b) = s
                    && let Some(T::Branch { yes, no, .. }) =
                        before.functions.get(f).and_then(|g| g.blocks.get(b)).map(|o| &o.term)
                    && yes != no
                    && let T::Jump { target } = &mut block_mut(m, f, b).term
                    && (*target == *yes || *target == *no)
                {
                    *target = if *target == *yes { *no } else { *yes };
                    return Ok(());
                }
            }
            // Its first calldata read of a constant word, at the next word.
            for &s in &wrote {
                if let Site::Inst(f, b, i) = s
                    && let Inst::Effect { effect: machine::Effect::Calldataload, args, .. } =
                        &mut block_mut(m, f, b).insts[i]
                    && let [Operand::Const { word }] = args.as_mut_slice()
                {
                    *word = plus(*word, 32);
                    return Ok(());
                }
            }
            // Its first constant plus one.
            for &s in &wrote {
                if let Some(Operand::Const { word }) =
                    operands(m, s).into_iter().find(|o| matches!(o, Operand::Const { .. }))
                {
                    *word = plus(*word, 1);
                    return Ok(());
                }
            }
            Err(none)
        }
        Mutation::MirCast => {
            let wrote = written(input()?, m, false);
            for &s in &wrote {
                if let Site::Inst(f, b, i) = s
                    && let Inst::Word { arg, .. } = &mut block_mut(m, f, b).insts[i]
                {
                    *arg = if *arg == konst(1) { konst(0) } else { konst(1) };
                    return Ok(());
                }
            }
            for &s in &wrote {
                if let Site::Inst(f, b, i) = s
                    && let Inst::Select { yes, no, .. } = &mut block_mut(m, f, b).insts[i]
                    && yes != no
                {
                    std::mem::swap(yes, no);
                    return Ok(());
                }
            }
            Err(none)
        }
        Mutation::MirPhi => {
            for s in written(input()?, m, true) {
                if let Site::Phi(f, b, i) = s
                    && let [(_, x), (_, y)] = block_mut(m, f, b).phis[i].1.as_mut_slice()
                    && x != y
                {
                    std::mem::swap(x, y);
                    return Ok(());
                }
            }
            Err(none)
        }
        Mutation::MirOp => {
            for s in written(input()?, m, true) {
                if let Site::Inst(f, b, i) = s
                    && let Inst::Pure { op, .. } = &mut block_mut(m, f, b).insts[i]
                    && let Some(new) = other_op(op)
                {
                    *op = new;
                    return Ok(());
                }
            }
            Err(none)
        }
        Mutation::MirSwapResults => {
            let values = m
                .functions
                .iter_mut()
                .flat_map(|f| f.blocks.iter_mut())
                .find_map(|b| match &mut b.term {
                    T::Leave { values } if values.len() > 1 => Some(values),
                    _ => None,
                })
                .ok_or(none)?;
            values.reverse();
            Ok(())
        }
        Mutation::MirUnboundResult => {
            let extra = m
                .functions
                .iter_mut()
                .flat_map(|f| f.blocks.iter_mut())
                .flat_map(|b| b.insts.iter_mut())
                .find_map(|i| match i {
                    Inst::Call { extras, .. } => extras.iter_mut().find(|e| e.is_some()),
                    _ => None,
                })
                .ok_or(none)?;
            *extra = None;
            Ok(())
        }
        _ => Err(EditError::WrongKind { mutation, kind: "mir" }),
    }
}

// ---------------------------------------------------------------------------------------------
// The mutant table and requests.

/// One mutation's entry in the mutant table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The class of refusal its mutant must get (`TheoremResult::class`).
    pub expected_class: String,
    /// What the mutation does, in words.
    pub description: String,
}

/// The mutant table (`negatives.json`): every mutation's expected class, by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// The entries, by mutation id.
    pub mutants: BTreeMap<String, Entry>,
}

/// The table this crate ships, `crates/certify/negatives.json`.
pub const TABLE: &str = include_str!("../negatives.json");

impl Table {
    /// Reads a table and checks it: an entry for every mutation, none for an unknown id, and no
    /// empty class.
    pub fn parse(text: &str) -> Result<Self> {
        let table: Self = serde_json::from_str(text)
            .map_err(|e| Error::Other(format!("the mutant table: {e}")))?;
        table.validate()?;
        Ok(table)
    }

    /// Reads and checks the table at `path`.
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&util::read_to_string(path)?)
            .map_err(|e| Error::Other(format!("{}: {e}", path.display())))
    }

    /// The table this crate ships, checked.
    pub fn builtin() -> Result<Self> {
        Self::parse(TABLE)
    }

    /// Checks that the table has an entry for every mutation, none for an unknown id, and no
    /// empty class.
    pub fn validate(&self) -> Result<()> {
        let missing: Vec<&str> = Mutation::ALL
            .iter()
            .map(|m| m.id())
            .filter(|id| !self.mutants.contains_key(*id))
            .collect();
        let unknown: Vec<&str> = self
            .mutants
            .keys()
            .map(String::as_str)
            .filter(|id| Mutation::from_id(id).is_none())
            .collect();
        let empty: Vec<&str> = self
            .mutants
            .iter()
            .filter(|(_, e)| e.expected_class.trim().is_empty())
            .map(|(id, _)| id.as_str())
            .collect();
        let mut problems = Vec::new();
        if !missing.is_empty() {
            problems.push(format!("no entry for {}", missing.join(", ")));
        }
        if !unknown.is_empty() {
            problems.push(format!("unknown ids {}", unknown.join(", ")));
        }
        if !empty.is_empty() {
            problems.push(format!("no expected class for {}", empty.join(", ")));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::Other(format!("the mutant table: {}", problems.join("; "))))
        }
    }

    /// The negative control of a mutation.
    pub fn negative(&self, mutation: Mutation) -> Result<Negative> {
        let entry = self
            .mutants
            .get(mutation.id())
            .ok_or_else(|| Error::Other(format!("the mutant table has no entry for {mutation}")))?;
        Ok(Negative { id: mutation.id().into(), expected_class: entry.expected_class.clone() })
    }
}

/// `path` with `.{tag}` before its extension.
fn tagged(path: &str, tag: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains('/') => {
            format!("{stem}.{tag}.{ext}")
        }
        _ => format!("{path}.{tag}"),
    }
}

/// Joins a path relative to `dir` (itself relative, with `/`).
fn join(dir: &str, rel: &str) -> String {
    if dir.is_empty() { rel.to_owned() } else { format!("{dir}/{rel}") }
}

/// Writes the mutant of `mutation` for the run whose request `base` is in `request_dir`:
/// `edited`, the edited copy of the stage file `stage_file` (as the stage manifest names it),
/// beside the original as `<stem>.<id>.json`, a copy of the stage manifest naming it (and its
/// digest) beside the manifest as `<stem>.<id>.json`, and returns the mutant's request: `base`
/// with that manifest, its own report path and the negative control from `table`. The request
/// itself is not written.
pub fn write_mutant(
    request_dir: &Path,
    base: &CertifyRequest,
    mutation: Mutation,
    stage_file: &str,
    edited: &Stage,
    table: &Table,
) -> Result<CertifyRequest> {
    let id = mutation.id();
    let negative = table.negative(mutation)?;
    let mut request = base.clone();
    let doc = request
        .documents
        .iter_mut()
        .find(|d| d.kind == Kind::StageManifest)
        .ok_or_else(|| Error::Other("the request names no stage manifest".into()))?;
    let manifest_path = request_dir.join(&doc.path);
    let mut manifest = StageManifest::read(&util::read_to_string(&manifest_path)?)
        .map_err(|e| Error::Other(format!("{}: {e}", manifest_path.display())))?;
    let entry = manifest
        .stages
        .iter_mut()
        .find(|s| s.file == stage_file)
        .ok_or_else(|| Error::Other(format!("the stage manifest has no stage {stage_file}")))?;

    let stage_bytes = Envelope::new(edited.clone()).to_json_compact();
    entry.file = tagged(stage_file, id);
    entry.sha256 = util::sha256(stage_bytes.as_bytes());
    let manifest_dir = manifest_path.parent().unwrap_or(request_dir);
    util::write(&manifest_dir.join(&entry.file), &stage_bytes)?;

    let manifest_bytes = manifest.write();
    let dir = doc.path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    let name = doc.path.rsplit('/').next().unwrap_or(&doc.path).to_owned();
    doc.path = join(&dir, &tagged(&name, id));
    doc.sha256 = util::sha256(manifest_bytes.as_bytes());
    util::write(&request_dir.join(&doc.path), &manifest_bytes)?;

    request.report = tagged(&base.report, id);
    request.negative = Some(negative);
    Ok(request)
}
