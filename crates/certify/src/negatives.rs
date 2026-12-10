//! Negative controls: meaning-changing edits of a run's stage documents, each of which the proofs
//! must refuse.
//!
//! Each [`Mutation`] finds its site in a [`Stage`] the way the text edits of
//! `tools/certify/negative.sh` find theirs in the exported artifacts, and edits the typed program
//! there: an opcode for another, a constant or a key moved by one, a check, a log or a hash
//! dropped, a branch taken the other way, a jump table's entries swapped. A stage without the
//! code a mutation needs has no site for it ([`EditError::NoSite`]), which a run counts as a skip.
//! [`write_mutant`] writes each mutant in a directory of its own, `negatives/<id>/` beside the
//! run's request: the edited stage under its own name, the run's other stages and documents
//! copied, and the stage manifest and assembly certificates bound to the edit. It returns the
//! [`CertifyRequest`] of the mutant, whose `negative` names the mutation and the class of refusal
//! it must get. The classes are solidity-lean's: [`Table`] reads each mutation's from its entry in
//! solidity-lean's table (`Certify/Negative/table.json`), never from a copy of its own.

use crate::{Error, Result, closure, util};
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use solar_certify_schema::{
    Body, Envelope, Kind, Sha256, Word,
    cert::AsmCert,
    manifest::StageManifest,
    request::{Budget, CertifyRequest, Negative},
    stage::{
        Program, Stage,
        evm::{self, Instr, MemoryOp, Op},
        machine::{self, CallKind, Effect},
        mir,
    },
};
use std::{
    collections::BTreeMap,
    fmt,
    path::{Component, Path, PathBuf},
};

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
    /// MIR, against the pass's input: the first two-input phi it added in live code with its
    /// inputs swapped; when every such phi is dead code (on no path from the entry block, or
    /// only on the failure path of a lowered fact), its first test or subtraction in live code
    /// with its operands swapped.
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

    /// The id of the mutation's entry in solidity-lean's table ([`LEAN_TABLE`]), which names the
    /// stage it edits by role: `<last>` for the final EVM IR, `<mir>` for a MIR pass's output and
    /// `<last-mir>` for the last MIR.
    pub fn lean_id(self) -> String {
        let id = self.id();
        match self {
            _ if self.edits_last_mir() => format!("<last-mir>-{}", &id["mir-".len()..]),
            _ if self.is_mir() => format!("<mir>-{}", &id["mir-".len()..]),
            _ => format!("<last>-{}", &id["evm-".len()..]),
        }
    }

    /// Whether it edits the last lowered MIR stage only, as its Lean entry (`<last-mir>-*`) says,
    /// rather than the output of any MIR pass.
    pub const fn edits_last_mir(self) -> bool {
        matches!(self, Self::MirSwapResults | Self::MirUnboundResult)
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
                write!(f, "{mutation}: does not edit {kind} stages")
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
            // 2^k - 1 for k = 8, 16, ..., 248, as negative.sh's masks.
            let mask =
                |w: Word| (1..=31).any(|k| w.0 == (U256::from(1u8) << (8 * k)) - U256::from(1u8));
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

/// The blocks of `after` that run, by function and block: those its entry block (`bb0`)
/// reaches, as negative.sh's `dead()` finds them. A branch on a lowered fact (a value the pass
/// computes in a block where it dropped an `assume` of `before`) reaches only its `no` target:
/// the fact holds on every run the stage proof covers, so the check's failure path never runs, and
/// an edit there is no mutant.
fn live_blocks(
    before: &mir::Module,
    after: &mir::Module,
) -> std::collections::BTreeSet<(usize, usize)> {
    use mir::{Inst, Operand, Terminator as T};
    let mut live = std::collections::BTreeSet::new();
    for (f, func) in after.functions.iter().enumerate() {
        let mut todo = vec![0usize];
        while let Some(b) = todo.pop() {
            let Some(block) = func.blocks.get(b) else { continue };
            if !live.insert((f, b)) {
                continue;
            }
            let old = before.functions.get(f).and_then(|g| g.blocks.get(b));
            let dropped_assume = old.is_some_and(|o| {
                o.insts.iter().any(|i| matches!(i, Inst::Assume { .. }) && !block.insts.contains(i))
            });
            let facts: Vec<u32> = block
                .insts
                .iter()
                .filter(|_| dropped_assume)
                .filter(|i| old.is_none_or(|o| !o.insts.contains(i)))
                .filter_map(|i| match i {
                    Inst::Pure { dst, .. } | Inst::Ne { dst, .. } => Some(*dst),
                    _ => None,
                })
                .collect();
            match &block.term {
                T::Jump { target } => todo.push(*target as usize),
                T::Branch { condition: Operand::Value { id }, no, .. } if facts.contains(id) => {
                    todo.push(*no as usize)
                }
                T::Branch { yes, no, .. } => todo.extend([*yes as usize, *no as usize]),
                T::Switch { default, cases, .. } => {
                    todo.push(*default as usize);
                    todo.extend(cases.iter().map(|(_, t)| *t as usize));
                }
                T::Ret { .. }
                | T::Revert { .. }
                | T::Stop
                | T::Invalid
                | T::TailCall { .. }
                | T::Leave { .. } => {}
            }
        }
    }
    live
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
            let before = input()?;
            let live = live_blocks(before, m);
            let fresh = written(before, m, true);
            let in_live = |s: &&Site| {
                let (Site::Phi(f, b, _) | Site::Inst(f, b, _) | Site::Term(f, b)) = **s;
                live.contains(&(f, b))
            };
            let two_inputs = |m: &mir::Module, s: Site| {
                matches!(s, Site::Phi(f, b, i)
                    if matches!(m.functions[f].blocks[b].phis[i].1.as_slice(), [(_, x), (_, y)] if x != y))
            };
            // The first two-input phi it added in live code, its inputs swapped.
            for &s in fresh.iter().filter(in_live) {
                if two_inputs(m, s)
                    && let Site::Phi(f, b, i) = s
                    && let [(_, x), (_, y)] = block_mut(m, f, b).phis[i].1.as_mut_slice()
                {
                    std::mem::swap(x, y);
                    return Ok(());
                }
            }
            // When every such phi is dead code, the first test or subtraction it wrote in live
            // code, its operands swapped.
            if fresh.iter().any(|&s| two_inputs(m, s)) {
                for &s in fresh.iter().filter(in_live) {
                    if let Site::Inst(f, b, i) = s
                        && let Inst::Pure { op, args, .. } = &mut block_mut(m, f, b).insts[i]
                        && matches!(
                            op,
                            Op::Lt
                                | Op::Gt
                                | Op::Slt
                                | Op::Sgt
                                | Op::Sub
                                | Op::Div
                                | Op::Sdiv
                                | Op::Mod
                                | Op::Smod
                                | Op::Shl
                                | Op::Shr
                                | Op::Sar
                        )
                        && let [x, y] = args.as_mut_slice()
                        && x != y
                    {
                        std::mem::swap(x, y);
                        return Ok(());
                    }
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
pub struct Entry {
    /// The class of refusal its mutant must get (`TheoremResult::class`).
    pub expected_class: String,
    /// What the mutation does, in words: the Lean entry's `edit`.
    pub description: String,
}

/// The mutant table: every mutation's expected class, by id, read from solidity-lean's table
/// ([`LEAN_TABLE`], [`Table::from_lean`]), the one place the classes are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// The entries, by mutation id.
    pub mutants: BTreeMap<String, Entry>,
}

/// solidity-lean's negative-control table, relative to its checkout: what `certify negatives
/// table` writes from `Certify.Negative.table`.
pub const LEAN_TABLE: &str = "Certify/Negative/table.json";

/// The SHA-256 of [`LEAN_TABLE`] at the pinned solidity-lean commit. [`Table::read_lean`] refuses
/// a checkout whose table differs, and the tests check the copy they read
/// (`tests/fixtures/negatives/table.json`) against it, so a pin that changes the table fails both
/// until the copy and this digest are taken from the new pin.
pub const LEAN_TABLE_SHA256: &str =
    "f944a014c57d32b289812c8934852d6ca537fa03c70517a7fad1e42be349a2a9";

/// One entry of solidity-lean's table, the fields the driver reads.
#[derive(Clone, Debug, Deserialize)]
struct LeanEntry {
    id: String,
    expected_class: Option<String>,
    #[serde(default)]
    acceptable_classes: Vec<String>,
    #[serde(default)]
    control: bool,
    #[serde(default)]
    edit: String,
}

impl Table {
    /// The table of solidity-lean's table text ([`LEAN_TABLE`]): each mutation's entry is the
    /// Lean entry of its [`Mutation::lean_id`]. Refuses a mutation with no Lean entry, or whose
    /// entry is a control, has no expected class or accepts further classes (a control compares
    /// one class).
    pub fn from_lean(text: &str) -> Result<Self> {
        let entries: Vec<LeanEntry> = serde_json::from_str(text)
            .map_err(|e| Error::Other(format!("the mutant table: {LEAN_TABLE}: {e}")))?;
        let mut mutants = BTreeMap::new();
        let mut problems = Vec::new();
        for &m in Mutation::ALL {
            let lean_id = m.lean_id();
            let mut found = entries.iter().filter(|e| e.id == lean_id);
            let (Some(e), None) = (found.next(), found.next()) else {
                problems.push(format!("{m}: {LEAN_TABLE} has not one entry {lean_id}"));
                continue;
            };
            let class = e.expected_class.as_deref().map(str::trim).unwrap_or_default();
            if e.control || class.is_empty() {
                problems.push(format!("{m}: {lean_id} expects no refusal class"));
            } else if !e.acceptable_classes.is_empty() {
                problems.push(format!(
                    "{m}: {lean_id} also accepts {}",
                    e.acceptable_classes.join(", ")
                ));
            } else {
                let entry = Entry { expected_class: class.into(), description: e.edit.clone() };
                mutants.insert(m.id().to_string(), entry);
            }
        }
        if !problems.is_empty() {
            return Err(Error::Other(format!("the mutant table: {}", problems.join("; "))));
        }
        let table = Self { mutants };
        table.validate()?;
        Ok(table)
    }

    /// The table of the solidity-lean checkout `checkout`: its [`LEAN_TABLE`], which must be the
    /// pinned commit's ([`LEAN_TABLE_SHA256`]).
    pub fn read_lean(checkout: &Path) -> Result<Self> {
        let path = checkout.join(LEAN_TABLE);
        let bytes = std::fs::read(&path)
            .map_err(|e| Error::Other(format!("the mutant table: {}: {e}", path.display())))?;
        let digest = util::sha256_hex(&bytes);
        if digest != LEAN_TABLE_SHA256 {
            return Err(Error::Other(format!(
                "the mutant table: {} has SHA-256 {digest}, not the pinned {LEAN_TABLE_SHA256}",
                path.display()
            )));
        }
        let text = String::from_utf8(bytes)
            .map_err(|e| Error::Other(format!("the mutant table: {}: {e}", path.display())))?;
        Self::from_lean(&text)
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

/// The directory, relative to the run's, that holds each mutant's own directory.
pub const NEGATIVES_DIR: &str = "negatives";

/// The mutant's request, in its directory: the run's request file name.
pub const MUTANT_REQUEST: &str = "certify_request.json";

/// The directory of the mutant of `mutation`, relative to the run's: `negatives/<id>`.
pub fn mutant_dir(mutation: Mutation) -> String {
    format!("{NEGATIVES_DIR}/{}", mutation.id())
}

/// Where the request of the mutant of `mutation` goes, for the run whose request is in
/// `request_dir`: `negatives/<id>/certify_request.json`.
pub fn mutant_request(request_dir: &Path, mutation: Mutation) -> PathBuf {
    request_dir.join(mutant_dir(mutation)).join(MUTANT_REQUEST)
}

/// The directory, in a run's `Certified/<name>/`, under which Lean's `certify modules` writes a
/// negative control's own modules: `Negative/<id'>/`, whose module root is
/// `<name>.Negative.<id'>` ([`module_id`]).
pub const NEGATIVE_MODULES_DIR: &str = "Negative";

/// The name Lean gives mutation id `id` in a negative control's module path: every character
/// outside `[A-Za-z0-9_]` replaced by `_`, and `n` before a name that starts with a digit.
pub fn module_id(id: &str) -> String {
    let mut out: String =
        id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'n');
    }
    out
}

/// The mutation whose control's modules Lean writes under `Negative/<name>/`, if any.
pub fn from_module_id(name: &str) -> Option<Mutation> {
    Mutation::ALL.iter().copied().find(|m| module_id(m.id()) == name)
}

/// The module budgets of the negative control `id` of the run `name` whose own are `budgets`:
/// each under the control's module root, `<name>.Negative.<id'>` ([`module_id`]), where Lean
/// names the control's module of each of the run's. Refused for a budget of a module outside
/// the run's root `<name>`, which the control has no module for.
pub fn mutant_budgets(
    name: &str,
    id: &str,
    budgets: &BTreeMap<String, Budget>,
) -> Result<BTreeMap<String, Budget>> {
    let root = format!("{name}.{NEGATIVE_MODULES_DIR}.{}", module_id(id));
    budgets
        .iter()
        .map(|(module, budget)| {
            let rel = module.strip_prefix(name).and_then(|m| m.strip_prefix('.')).ok_or_else(|| {
                Error::Other(format!(
                    "the budget of {module} is outside the run's modules ({name}.<...>), so the negative control {id} has no module for it"
                ))
            })?;
            Ok((format!("{root}.{rel}"), *budget))
        })
        .collect()
}

/// Refuses mutation ids two of which Lean would write under the same `Negative/<id'>/`
/// ([`module_id`]): their controls would build each other's modules.
pub fn check_module_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut seen = BTreeMap::new();
    for id in ids {
        let name = module_id(id);
        if let Some(first) = seen.insert(name.clone(), id) {
            return Err(Error::refused(format!(
                "negatives {first} and {id} both write their Lean modules under {NEGATIVE_MODULES_DIR}/{name}/"
            )));
        }
    }
    Ok(())
}

/// Whether `file` is a stage file `-Zemit-lean-stages` writes: `Stage0.json`, `Sched.json`,
/// `Mir<N>.json` or `Evm<N>.json`. Lean names a run's stage modules from these names, and refuses
/// a manifest naming any other (solidity-lean's `Certify.Modules.isStageFile`).
pub fn is_stage_file(file: &str) -> bool {
    let Some(stem) = file.strip_suffix(".json") else { return false };
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    stem == "Stage0" || stem == "Sched" || numbered("Mir") || numbered("Evm")
}

/// `rel`, a path the request names, when it is relative and stays below the request's directory
/// (no root, `.` or `..` component).
fn below(rel: &str) -> Result<&Path> {
    let path = Path::new(rel);
    if rel.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(Error::Other(format!(
            "the request names {rel:?}, not a path below its directory, which a mutant's directory cannot hold"
        )));
    }
    Ok(path)
}

/// Reads `from` once, refuses it unless its SHA-256 is `sha256`, and returns its bytes.
fn read_checked(from: &Path, sha256: &Sha256) -> Result<Vec<u8>> {
    let bytes = util::read(from)?;
    let got = util::sha256(&bytes);
    if got != *sha256 {
        return Err(Error::Other(format!(
            "{} has SHA-256 {got}, not the {sha256} the run names",
            from.display()
        )));
    }
    Ok(bytes)
}

/// Writes the mutant of `mutation` for the run whose request `base` is in `request_dir`, in its own
/// directory [`mutant_dir`] (made afresh): `edited`, the edited copy of the stage file `stage_file`
/// (as the stage manifest names it), under its own name in a copy of the stage manifest's
/// directory, every other stage of the manifest copied unchanged, the manifest with the edited
/// stage's digest, and a copy of every other document the request names and of its source, each at
/// the path the request names it by, so that the mutant's request names its documents as the
/// run's does and its stage modules keep their names. Every file copied is checked against the
/// digest the run names, and an edit that leaves the stage as it was is refused. A run of a source
/// closure (`source_closure_sha256` set) gets the whole closure too (`closure.json` and
/// `closure/`, [`closure::copy`]), which Lean reads beside the request: the closure in
/// `request_dir` must be intact and have the digest the request binds.
///
/// Each assembly certificate the run names (`asm_cert`) is copied bound to the mutant: its
/// `stage_sha256` the digest of the mutant's copy of the stage it names, its `bytecode_sha256`
/// the mutant's manifest's. Lean uses a certificate only for the stage and bytecode it names and
/// refuses any other use with the class `asm_target`, before any check of the stages, so the run's
/// own certificate would stop every mutant there. The certificate is untrusted: the kernel checks
/// it against the mutant's stage and bytecode as it checks the run's.
///
/// Returns the mutant's request: `base` with the mutant's manifest and certificate digests, its
/// module budgets under the control's module root ([`mutant_budgets`]) and the negative control
/// from `table`, to be written at [`mutant_request`]; its report, as every document, is relative
/// to it, so Lean's reports of the mutant stay in its directory.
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
    if let Some(bound) = base.source_closure_sha256 {
        let (closure, _) = closure::check(request_dir)?;
        if closure.source_closure_sha256 != bound {
            return Err(Error::refused(format!(
                "the run's closure has the digest {}, not the {bound} its request binds",
                closure.source_closure_sha256
            )));
        }
    }
    let mut request = base.clone();
    request.lean.budgets = mutant_budgets(&base.name, id, &base.lean.budgets)?;
    let doc = request
        .documents
        .iter_mut()
        .find(|d| d.kind == Kind::StageManifest)
        .ok_or_else(|| Error::Other("the request names no stage manifest".into()))?;
    let manifest_rel = below(&doc.path)?.to_path_buf();
    let manifest_path = request_dir.join(&manifest_rel);
    let manifest_text = String::from_utf8(read_checked(&manifest_path, &doc.sha256)?)
        .map_err(|e| Error::Other(format!("{}: {e}", manifest_path.display())))?;
    let mut manifest = StageManifest::read(&manifest_text)
        .map_err(|e| Error::Other(format!("{}: {e}", manifest_path.display())))?;
    if let Some(s) = manifest.stages.iter().find(|s| !is_stage_file(&s.file)) {
        return Err(Error::Other(format!(
            "the stage manifest names {}, not a stage -Zemit-lean-stages writes",
            s.file
        )));
    }
    if !manifest.stages.iter().any(|s| s.file == stage_file) {
        return Err(Error::Other(format!("the stage manifest has no stage {stage_file}")));
    }

    let out = request_dir.join(mutant_dir(mutation));
    match std::fs::remove_dir_all(&out) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(format!("removing {}", out.display()), e)),
    }
    if base.source_closure_sha256.is_some() {
        closure::copy(request_dir, &out)?;
    }
    let stages_rel = manifest_rel.parent().unwrap_or(Path::new(""));
    let stage_bytes = Envelope::new(edited.clone()).try_to_json_compact()?;
    for entry in &mut manifest.stages {
        let from = request_dir.join(stages_rel).join(&entry.file);
        let to = out.join(stages_rel).join(&entry.file);
        let original = read_checked(&from, &entry.sha256)?;
        if entry.file == stage_file {
            let unchanged = std::str::from_utf8(&original)
                .ok()
                .and_then(|text| Stage::read(text).ok())
                .is_some_and(|stage| stage == *edited);
            if unchanged {
                return Err(Error::Other(format!("the mutant {id} leaves {stage_file} as it is")));
            }
            entry.sha256 = util::sha256(stage_bytes.as_bytes());
            util::write(&to, &stage_bytes)?;
        } else {
            util::write(&to, &original)?;
        }
    }
    let manifest_bytes = manifest.clone().try_write()?;
    doc.sha256 = util::sha256(manifest_bytes.as_bytes());
    util::write(&out.join(&manifest_rel), &manifest_bytes)?;

    let source = (&request.source.path, &request.source.sha256);
    let others = request
        .documents
        .iter()
        .filter(|d| d.kind != Kind::StageManifest && d.kind != Kind::AsmCert)
        .map(|d| (&d.path, &d.sha256))
        .chain(std::iter::once(source));
    for (rel, sha256) in others {
        let rel = below(rel)?;
        util::write(&out.join(rel), read_checked(&request_dir.join(rel), sha256)?)?;
    }
    // NOTE: bound, never inferred again: the mutant's final EVM IR need not assemble to its
    // bytecode (an EVM IR mutant keeps the run's), so the inference would refuse most mutants.
    for doc in request.documents.iter_mut().filter(|d| d.kind == Kind::AsmCert) {
        let rel = below(&doc.path)?;
        let from = request_dir.join(rel);
        let text = String::from_utf8(read_checked(&from, &doc.sha256)?)
            .map_err(|e| Error::Other(format!("{}: {e}", from.display())))?;
        let mut cert =
            AsmCert::read(&text).map_err(|e| Error::Other(format!("{}: {e}", from.display())))?;
        let Some(entry) = manifest.stages.iter().find(|s| s.file == cert.stage) else {
            return Err(Error::Other(format!(
                "{}: names the stage {}, which the stage manifest does not",
                from.display(),
                cert.stage
            )));
        };
        cert.stage_sha256 = entry.sha256;
        cert.bytecode_sha256 = manifest.bytecode.sha256;
        let bytes = cert.try_write()?;
        doc.sha256 = util::sha256(bytes.as_bytes());
        util::write(&out.join(rel), &bytes)?;
    }
    below(&request.report)?;
    request.negative = Some(negative);
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir::{Inst, Operand as O, Terminator as T};
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::{
        Hex, Sha256,
        manifest::{Bytecode, Compiler, SourceFile, StageEntry, StageKind},
        request::{DocumentRef, LeanOptions, Tier},
    };

    fn w(n: u64) -> Word {
        Word::from_u64(n)
    }

    fn eff(effect: Effect, arity: u32) -> Instr {
        Instr::Effect { effect, arity }
    }

    fn topic() -> Word {
        "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef".parse().expect("word")
    }

    /// A program with a site for every EVM IR mutation.
    fn evm_stage() -> Stage {
        let store = Instr::Op { op: MemoryOp::Store };
        let blocks = vec![
            vec![
                eff(Effect::Callvalue, 0),
                Instr::Jumpi { target: 4 },
                push(w(1)),
                push(w(2)),
                stack(Op::Add),
                push(w(3)),
                stack(Op::Mul),
                push(w(7)),
                eff(Effect::Sstore, 2),
            ],
            vec![
                eff(Effect::Caller, 0),
                push(w(0)),
                store.clone(),
                push(w(5)),
                push(w(32)),
                store.clone(),
                push(w(64)),
                push(w(0)),
                eff(Effect::Keccak256, 2),
                push(w(0)),
                store.clone(),
                push(w(32)),
                store,
                push(w(64)),
                push(w(0)),
                eff(Effect::Keccak256, 2),
                eff(Effect::Sload, 1),
                stack(Op::Dup { index: 0 }),
                Instr::Jumpi { target: 4 },
                push(w(0xff)),
                stack(Op::Dup { index: 1 }),
                stack(Op::Gt),
                Instr::Jumpi { target: 3 },
                stack(Op::Not),
                stack(Op::Iszero),
                Instr::Jumpi { target: 2 },
            ],
            vec![
                push(topic()),
                push(w(0x20)),
                push(w(0x80)),
                eff(Effect::Log { topics: 3 }, 5),
                eff(Effect::Call { kind: CallKind::Staticcall }, 6),
                stack(Op::Iszero),
                Instr::Jumpi { target: 4 },
                Instr::JumpTable { targets: vec![6, 7] },
            ],
            vec![push(w(0x4e487b71)), push(w(17)), Instr::Revert],
            vec![push(w(0)), push(w(0)), Instr::Revert],
            vec![
                push(w(1)),
                stack(Op::Add),
                push(w(10)),
                stack(Op::Lt),
                Instr::Jumpi { target: 5 },
                Instr::Stop,
            ],
            vec![Instr::Stop],
            vec![Instr::Stop],
        ];
        let blocks = blocks
            .into_iter()
            .enumerate()
            .map(|(i, instrs)| evm::Block { label: i as u32 * 10, instrs })
            .collect();
        Stage {
            contract: "C".into(),
            index: 3,
            pass: "legalize-revert".into(),
            program: Program::Evm(evm::Program { blocks }),
        }
    }

    fn json<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).expect("serializes")
    }

    fn lines(s: &Stage) -> Vec<String> {
        match &s.program {
            Program::Evm(p) | Program::Sched(p) => p
                .blocks
                .iter()
                .enumerate()
                .flat_map(|(b, bl)| bl.instrs.iter().map(move |i| format!("bb{b} {}", json(i))))
                .collect(),
            Program::Mir(m) => m
                .functions
                .iter()
                .enumerate()
                .flat_map(|(f, func)| {
                    func.blocks.iter().enumerate().flat_map(move |(b, bl)| {
                        let at = format!("f{f} bb{b}");
                        bl.phis
                            .iter()
                            .map({
                                let at = at.clone();
                                move |p| format!("{at} phi {}", json(p))
                            })
                            .chain(bl.insts.iter().map({
                                let at = at.clone();
                                move |i| format!("{at} {}", json(i))
                            }))
                            .chain(std::iter::once(format!("{at} term {}", json(&bl.term))))
                    })
                })
                .collect(),
        }
    }

    /// The lines an edit removed and added.
    fn diff(before: &Stage, after: &Stage) -> String {
        let (a, b) = (lines(before), lines(after));
        let kept_b = matched(&a, &b);
        let kept_a = matched(&b, &a);
        let mut out = String::new();
        for (l, k) in a.iter().zip(&kept_a) {
            if !k {
                out.push_str(&format!("- {l}\n"));
            }
        }
        for (l, k) in b.iter().zip(&kept_b) {
            if !k {
                out.push_str(&format!("+ {l}\n"));
            }
        }
        out
    }

    fn summary(stage: &Stage, input: Option<&Stage>, ms: &[Mutation]) -> String {
        ms.iter()
            .map(|m| match m.apply(stage, input) {
                Ok(edited) => format!("== {m}\n{}", diff(stage, &edited)),
                Err(e) => format!("== {m}\n! {e}\n"),
            })
            .collect()
    }

    #[test]
    fn evm_edits() {
        let stage = evm_stage();
        let evm: Vec<Mutation> = Mutation::ALL.iter().copied().filter(|m| !m.is_mir()).collect();
        assert_data_eq!(
            summary(&stage, None, &evm),
            str![[r#"
== evm-add-sub
- bb0 {"op":{"op":{"stack":{"op":"add"}}}}
+ bb0 {"op":{"op":{"stack":{"op":"sub"}}}}
== evm-sstore-key
- bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0x7"}}}}}}
+ bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0x8"}}}}}}
== evm-no-callvalue-check
- bb0 {"jumpi":{"target":4}}
+ bb0 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-no-overflow-check
- bb1 {"jumpi":{"target":3}}
+ bb1 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-no-log
- bb2 {"effect":{"effect":{"log":{"topics":3}},"arity":5}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-no-keccak
- bb1 {"effect":{"effect":"keccak256","arity":2}}
+ bb1 {"op":{"op":{"stack":{"op":"add"}}}}
== evm-log-topic
- bb2 {"op":{"op":{"stack":{"op":{"push":{"value":"0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"}}}}}}
+ bb2 {"op":{"op":{"stack":{"op":{"push":{"value":"0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3f0"}}}}}}
== evm-log-offset
- bb2 {"op":{"op":{"stack":{"op":{"push":{"value":"0x80"}}}}}}
+ bb2 {"op":{"op":{"stack":{"op":{"push":{"value":"0xa0"}}}}}}
== evm-mapping-key
+ bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0x1"}}}}}}
+ bb1 {"op":{"op":{"stack":{"op":"add"}}}}
== evm-mapping-slot
- bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0x5"}}}}}}
+ bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0x6"}}}}}}
== evm-nested-mapping-key
+ bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0x1"}}}}}}
+ bb1 {"op":{"op":{"stack":{"op":"add"}}}}
== evm-log-swap-topics
+ bb2 {"op":{"op":{"stack":{"op":{"swap":{"index":0}}}}}}
== evm-no-storage-check
- bb1 {"jumpi":{"target":4}}
+ bb1 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-no-all-ones-branch
- bb1 {"jumpi":{"target":2}}
+ bb1 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-mul-add
- bb0 {"op":{"op":{"stack":{"op":"mul"}}}}
+ bb0 {"op":{"op":{"stack":{"op":"add"}}}}
== evm-no-narrow-check
- bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0xff"}}}}}}
- bb1 {"op":{"op":{"stack":{"op":{"dup":{"index":1}}}}}}
- bb1 {"op":{"op":{"stack":{"op":"gt"}}}}
+ bb1 {"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}}
== evm-call-kind
- bb2 {"effect":{"effect":{"call":{"kind":"staticcall"}},"arity":6}}
+ bb2 {"effect":{"effect":{"call":{"kind":"delegatecall"}},"arity":6}}
== evm-no-call-check
- bb2 {"jumpi":{"target":4}}
+ bb2 {"op":{"op":{"stack":{"op":"pop"}}}}
== evm-jump-table
- bb2 {"jumpTable":{"targets":[6,7]}}
+ bb2 {"jumpTable":{"targets":[7,6]}}
== evm-loop-add-sub
- bb5 {"op":{"op":{"stack":{"op":"add"}}}}
+ bb5 {"op":{"op":{"stack":{"op":"sub"}}}}
== evm-loop-exit
+ bb5 {"op":{"op":{"stack":{"op":"iszero"}}}}

"#]]
        );
    }

    #[test]
    fn no_site() {
        let empty = Stage {
            contract: "C".into(),
            index: 0,
            pass: "stack-schedule".into(),
            program: Program::Sched(evm::Program {
                blocks: vec![evm::Block { label: 0, instrs: vec![Instr::Stop] }],
            }),
        };
        for m in Mutation::ALL {
            let e = m.apply(&empty, None).expect_err("no site");
            let want = if m.is_mir() {
                EditError::WrongKind { mutation: *m, kind: "sched" }
            } else {
                EditError::NoSite(*m)
            };
            assert_eq!(e, want);
        }
        assert_data_eq!(
            EditError::NoSite(Mutation::NoLog).to_string(),
            str!["evm-no-log: the stage has no such code"]
        );
    }

    fn mir_stage(index: u32, blocks: Vec<mir::Block>) -> Stage {
        Stage {
            contract: "C".into(),
            index,
            pass: "simplify-cfg".into(),
            program: Program::Mir(mir::Module {
                functions: vec![mir::Function {
                    name: "f".into(),
                    blocks,
                    params: vec![0],
                    entry_heap: Some(w(0x80)),
                }],
                entry: 0,
            }),
        }
    }

    fn v(id: u32) -> O {
        O::Value { id }
    }

    fn c(n: u64) -> O {
        O::Const { word: w(n) }
    }

    fn block(phis: Vec<(u32, Vec<(u32, O)>)>, insts: Vec<Inst>, term: T) -> mir::Block {
        mir::Block { phis, insts, term }
    }

    fn mir_pair() -> (Stage, Stage) {
        let add = Inst::Pure { dst: 1, op: Op::Add, args: vec![v(0), c(1)] };
        let before = mir_stage(
            1,
            vec![
                block(vec![], vec![add.clone()], T::Branch { condition: v(1), yes: 1, no: 2 }),
                block(vec![], vec![], T::Stop),
                block(vec![], vec![], T::Stop),
            ],
        );
        let after = mir_stage(
            2,
            vec![
                block(
                    vec![],
                    vec![
                        add,
                        Inst::Pure { dst: 2, op: Op::Lt, args: vec![v(1), c(5)] },
                        Inst::Effect {
                            dst: Some(3),
                            effect: Effect::Calldataload,
                            args: vec![c(4)],
                        },
                        Inst::Word { dst: 4, arg: v(3) },
                        Inst::Select { dst: 5, condition: v(2), yes: v(3), no: v(4) },
                    ],
                    T::Jump { target: 1 },
                ),
                block(
                    vec![(6, vec![(0, v(1)), (2, c(0))])],
                    vec![Inst::Call {
                        dst: Some(7),
                        callee: 0,
                        args: vec![],
                        extras: vec![None, Some(8)],
                        publish: None,
                    }],
                    T::Leave { values: vec![v(6), v(7)] },
                ),
                block(vec![], vec![], T::Stop),
            ],
        );
        (before, after)
    }

    #[test]
    fn mir_edits() {
        let (before, after) = mir_pair();
        let mir: Vec<Mutation> = Mutation::ALL.iter().copied().filter(|m| m.is_mir()).collect();
        assert_data_eq!(
            summary(&after, Some(&before), &mir),
            str![[r#"
== mir-wrote
- f0 bb0 term {"jump":{"target":1}}
+ f0 bb0 term {"jump":{"target":2}}
== mir-wrote-cast
- f0 bb0 {"word":{"dst":4,"arg":{"value":{"id":3}}}}
+ f0 bb0 {"word":{"dst":4,"arg":{"const":{"word":"0x1"}}}}
== mir-wrote-phi
- f0 bb1 phi [6,[[0,{"value":{"id":1}}],[2,{"const":{"word":"0x0"}}]]]
+ f0 bb1 phi [6,[[0,{"const":{"word":"0x0"}}],[2,{"value":{"id":1}}]]]
== mir-wrote-op
- f0 bb0 {"pure":{"dst":2,"op":"lt","args":[{"value":{"id":1}},{"const":{"word":"0x5"}}]}}
+ f0 bb0 {"pure":{"dst":2,"op":"gt","args":[{"value":{"id":1}},{"const":{"word":"0x5"}}]}}
== mir-swap-results
- f0 bb1 term {"leave":{"values":[{"value":{"id":6}},{"value":{"id":7}}]}}
+ f0 bb1 term {"leave":{"values":[{"value":{"id":7}},{"value":{"id":6}}]}}
== mir-unbound-result
- f0 bb1 {"call":{"dst":7,"callee":0,"args":[],"extras":[null,8],"publish":null}}
+ f0 bb1 {"call":{"dst":7,"callee":0,"args":[],"extras":[null,null],"publish":null}}

"#]]
        );
        assert_eq!(
            Mutation::MirWrote.apply(&after, None),
            Err(EditError::NeedsInput(Mutation::MirWrote))
        );
    }

    #[test]
    fn narrow_checks_up_to_uint248() {
        // negative.sh's masks are 2^k - 1 for k = 8, 16, ..., 248: a uint248 product's range
        // test pushes 31 bytes.
        let mut out = String::new();
        for k in [8u32, 248] {
            let mask = Word((U256::from(1u8) << k) - U256::from(1u8));
            let stage = Stage {
                contract: "C".into(),
                index: 3,
                pass: "legalize-revert".into(),
                program: Program::Evm(evm::Program {
                    blocks: vec![evm::Block {
                        label: 0,
                        instrs: vec![
                            push(mask),
                            stack(Op::Dup { index: 0 }),
                            stack(Op::Gt),
                            Instr::Jumpi { target: 0 },
                        ],
                    }],
                }),
            };
            out.push_str(&summary(&stage, None, &[Mutation::NoNarrowCheck]));
        }
        assert_data_eq!(
            out,
            str![[r#"
== evm-no-narrow-check
- bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0xff"}}}}}}
- bb0 {"op":{"op":{"stack":{"op":{"dup":{"index":0}}}}}}
- bb0 {"op":{"op":{"stack":{"op":"gt"}}}}
+ bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}}
== evm-no-narrow-check
- bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"}}}}}}
- bb0 {"op":{"op":{"stack":{"op":{"dup":{"index":0}}}}}}
- bb0 {"op":{"op":{"stack":{"op":"gt"}}}}
+ bb0 {"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}}

"#]]
        );
    }

    #[test]
    fn mir_phis_in_live_code_only() {
        let phi = |id: u32| (id, vec![(1, v(1)), (2, c(0))]);
        let lt = Inst::Pure { dst: 5, op: Op::Lt, args: vec![v(0), c(5)] };
        let before = mir_stage(
            1,
            vec![
                block(vec![], vec![], T::Stop),
                block(vec![], vec![], T::Jump { target: 3 }),
                block(vec![], vec![], T::Jump { target: 3 }),
                block(vec![], vec![], T::Stop),
            ],
        );
        let after = |entry: Vec<Inst>| {
            mir_stage(
                2,
                vec![
                    block(vec![], entry, T::Stop),
                    block(vec![], vec![], T::Jump { target: 3 }),
                    block(vec![], vec![], T::Jump { target: 3 }),
                    block(vec![phi(6)], vec![], T::Stop),
                ],
            )
        };
        let mut out = Vec::new();
        // bb3 is unreachable from bb0: its phi is no mutant, and nothing else was written.
        out.push(summary(&after(vec![]), Some(&before), &[Mutation::MirPhi]));
        // A test the pass wrote in live code takes its place, its operands swapped.
        out.push(summary(&after(vec![lt]), Some(&before), &[Mutation::MirPhi]));
        // A branch on a lowered fact reaches only its no target: the yes target is dead. A
        // branch on any other value reaches both.
        let assume = Inst::Assume { negated: false, op: Op::Lt, args: vec![v(0), c(9)] };
        let fact = Inst::Pure { dst: 9, op: Op::Lt, args: vec![v(0), c(9)] };
        let guarded = |branch: T| {
            let mut b = before.clone();
            let Program::Mir(m) = &mut b.program else { unreachable!() };
            m.functions[0].blocks[0].insts.push(assume.clone());
            let mut a = after(vec![fact.clone()]);
            let Program::Mir(m) = &mut a.program else { unreachable!() };
            m.functions[0].blocks[0].term = branch;
            (b, a)
        };
        for branch in [
            T::Branch { condition: v(9), yes: 3, no: 0 },
            T::Branch { condition: v(9), yes: 0, no: 3 },
            T::Branch { condition: v(0), yes: 3, no: 0 },
        ] {
            let (b, a) = guarded(branch);
            out.push(summary(&a, Some(&b), &[Mutation::MirPhi]));
        }
        assert_data_eq!(
            out.join(""),
            str![[r#"
== mir-wrote-phi
! mir-wrote-phi: the stage has no such code
== mir-wrote-phi
- f0 bb0 {"pure":{"dst":5,"op":"lt","args":[{"value":{"id":0}},{"const":{"word":"0x5"}}]}}
+ f0 bb0 {"pure":{"dst":5,"op":"lt","args":[{"const":{"word":"0x5"}},{"value":{"id":0}}]}}
== mir-wrote-phi
- f0 bb0 {"pure":{"dst":9,"op":"lt","args":[{"value":{"id":0}},{"const":{"word":"0x9"}}]}}
+ f0 bb0 {"pure":{"dst":9,"op":"lt","args":[{"const":{"word":"0x9"}},{"value":{"id":0}}]}}
== mir-wrote-phi
- f0 bb3 phi [6,[[1,{"value":{"id":1}}],[2,{"const":{"word":"0x0"}}]]]
+ f0 bb3 phi [6,[[1,{"const":{"word":"0x0"}}],[2,{"value":{"id":1}}]]]
== mir-wrote-phi
- f0 bb3 phi [6,[[1,{"value":{"id":1}}],[2,{"const":{"word":"0x0"}}]]]
+ f0 bb3 phi [6,[[1,{"const":{"word":"0x0"}}],[2,{"value":{"id":1}}]]]

"#]]
        );
    }

    #[test]
    fn mir_wrote_branch_first() {
        let before =
            mir_stage(0, vec![block(vec![], vec![], T::Stop), block(vec![], vec![], T::Stop)]);
        let after = mir_stage(
            1,
            vec![
                block(vec![], vec![], T::Branch { condition: v(0), yes: 0, no: 1 }),
                block(vec![], vec![], T::Stop),
            ],
        );
        let edited = Mutation::MirWrote.apply(&after, Some(&before)).expect("a site");
        assert_data_eq!(
            diff(&after, &edited),
            str![[r#"
- f0 bb0 term {"branch":{"condition":{"value":{"id":0}},"yes":0,"no":1}}
+ f0 bb0 term {"branch":{"condition":{"value":{"id":0}},"yes":1,"no":0}}

"#]]
        );
    }

    #[test]
    fn table() {
        let t = lean_table();
        assert_eq!(t.mutants.len(), Mutation::ALL.len());
        for m in Mutation::ALL {
            assert_eq!(Mutation::from_id(m.id()), Some(*m));
            assert_eq!(t.negative(*m).expect("entry").id, m.id());
        }
        let mut bad = t;
        bad.mutants.remove("evm-no-log");
        bad.mutants.insert(
            "evm-made-up".into(),
            Entry { expected_class: " ".into(), description: "nothing".into() },
        );
        let e = bad.validate().expect_err("invalid").to_string();
        assert_data_eq!(
            e,
            str![
                "the mutant table: no entry for evm-no-log; unknown ids evm-made-up; no expected class for evm-made-up"
            ]
        );
    }

    /// solidity-lean's table at the pin, the copy the tests read.
    fn lean_table_text() -> String {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/negatives/table.json");
        util::read_to_string(&path).expect("read")
    }

    fn lean_table() -> Table {
        Table::from_lean(&lean_table_text()).expect("the pinned table")
    }

    /// The copy is the pinned table, and a checkout is read only at that table.
    #[test]
    fn lean_table_is_the_pinned_one() {
        assert_eq!(util::sha256_hex(lean_table_text().as_bytes()), LEAN_TABLE_SHA256);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(LEAN_TABLE);
        util::write(&path, lean_table_text()).expect("write");
        assert_eq!(Table::read_lean(dir.path()).expect("the pinned table"), lean_table());
        util::write(&path, lean_table_text().replace("stage_check", "mismatch")).expect("write");
        let e = Table::read_lean(dir.path()).expect_err("another table").to_string();
        assert!(e.contains(&format!("not the pinned {LEAN_TABLE_SHA256}")), "{e}");
    }

    /// Every mutation takes its class from its own Lean entry: the call value check's is the
    /// entry `<last>-no-callvalue-check`, refused as `stage_check`, as are all the others at the
    /// pin.
    #[test]
    fn classes_are_the_lean_entries() {
        let t = lean_table();
        let callvalue = t.negative(Mutation::NoCallvalueCheck).expect("entry");
        assert_eq!(callvalue.id, "evm-no-callvalue-check");
        assert_eq!(callvalue.expected_class, "stage_check");
        assert_eq!(
            t.mutants["evm-no-callvalue-check"].description,
            "the jumpi after callvalue as a pop (the call goes on instead of reverting)"
        );
        let lean: Vec<(String, String)> = Mutation::ALL
            .iter()
            .map(|m| (m.lean_id(), t.negative(*m).expect("entry").expected_class))
            .collect();
        assert!(lean.iter().all(|(_, c)| c == "stage_check"), "{lean:?}");
        let ids: Vec<&str> = lean.iter().map(|(id, _)| id.as_str()).collect();
        assert_data_eq!(
            ids.join("\n"),
            str![[r#"
<last>-add-sub
<last>-sstore-key
<last>-no-callvalue-check
<last>-no-overflow-check
<last>-no-log
<last>-no-keccak
<last>-log-topic
<last>-log-offset
<last>-mapping-key
<last>-mapping-slot
<last>-nested-mapping-key
<last>-log-swap-topics
<last>-no-storage-check
<last>-no-all-ones-branch
<last>-mul-add
<last>-no-narrow-check
<last>-call-kind
<last>-no-call-check
<last>-jump-table
<last>-loop-add-sub
<last>-loop-exit
<mir>-wrote
<mir>-wrote-cast
<mir>-wrote-phi
<mir>-wrote-op
<last-mir>-swap-results
<last-mir>-unbound-result
"#]]
        );
    }

    /// A Lean table without a mutation's entry, or whose entry is a control or accepts further
    /// classes, is refused.
    #[test]
    fn lean_table_refusals() {
        let mut entries: Vec<serde_json::Value> =
            serde_json::from_str(&lean_table_text()).expect("json");
        for e in &mut entries {
            match e["id"].as_str() {
                Some("<last>-no-log") => e["id"] = "<last>-no-logs".into(),
                Some("<last>-add-sub") => e["control"] = true.into(),
                Some("<mir>-wrote") => e["acceptable_classes"] = serde_json::json!(["mismatch"]),
                Some("<last>-mul-add") => e["expected_class"] = serde_json::Value::Null,
                _ => {}
            }
        }
        let text = serde_json::to_string(&entries).expect("json");
        let e = Table::from_lean(&text).expect_err("refused").to_string();
        assert_data_eq!(
            e,
            str![
                "the mutant table: evm-add-sub: <last>-add-sub expects no refusal class; evm-no-log: Certify/Negative/table.json has not one entry <last>-no-log; evm-mul-add: <last>-mul-add expects no refusal class; mir-wrote: <mir>-wrote also accepts mismatch"
            ]
        );
    }

    fn run_dir(dir: &Path, files: &[(&str, StageKind, Option<&str>, &Stage)]) -> CertifyRequest {
        let digest = |s: &str| util::sha256(s.as_bytes());
        let mut stages = Vec::new();
        for (i, (file, kind, previous, stage)) in files.iter().enumerate() {
            let text = Envelope::new((*stage).clone()).to_json_compact();
            util::write(&dir.join("gen/C").join(file), &text).expect("write");
            stages.push(StageEntry {
                file: (*file).into(),
                sha256: digest(&text),
                definition: file.trim_end_matches(".json").to_lowercase(),
                kind: *kind,
                index: i as u32,
                pass: "pass".into(),
                pass_run: 0,
                previous: previous.map(Into::into),
            });
        }
        let manifest = StageManifest {
            contract: "C".into(),
            namespace: "Gen.C".into(),
            sources: vec![SourceFile { path: "C.sol".into(), sha256: Sha256::default() }],
            compiler: Compiler {
                version: "0.3.1".into(),
                commit: None,
                tree_clean: true,
                binary_sha256: Sha256::default(),
                profile: "release".into(),
            },
            arguments: vec![],
            evm_version: "osaka".into(),
            optimization: "gas".into(),
            stages,
            bytecode: Bytecode { hex: Hex(vec![0x00]), sha256: Sha256::default(), code_end: 1 },
            data: vec![],
            immutables: vec![],
            remappings: vec![],
            source_closure_sha256: None,
        };
        let manifest_text = manifest.write();
        let mut documents = vec![DocumentRef {
            kind: Kind::StageManifest,
            path: "gen/C/stages.json".into(),
            sha256: digest(&manifest_text),
        }];
        util::write(&dir.join("gen/C/stages.json"), &manifest_text).expect("write");
        for (kind, path, text) in
            [(Kind::Interface, "facts/C/interface.json", "{}\n"), (Kind::Pins, "pins.json", "[]\n")]
        {
            util::write(&dir.join(path), text).expect("write");
            documents.push(DocumentRef { kind, path: path.into(), sha256: digest(text) });
        }
        util::write(&dir.join("C.sol"), "contract C {}\n").expect("write");
        CertifyRequest {
            name: "entry_1".into(),
            contract: "C".into(),
            module: "Certified.entry_1".into(),
            tier: Tier::Compiled,
            source: SourceFile { path: "C.sol".into(), sha256: digest("contract C {}\n") },
            source_closure_sha256: None,
            documents,
            constructor_args: vec![],
            lean: LeanOptions::new(200000, None),
            report: "lean_report.json".into(),
            succeeds_witness: None,
            routes: vec![],
            any_caller: false,
            constructor_widths: vec![],
            negative: None,
        }
    }

    fn the_table() -> Table {
        lean_table()
    }

    /// Every file under `dir`, relative to it, sorted.
    fn files_under(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).expect("read_dir") {
                let path = e.expect("entry").path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.push(path.strip_prefix(root).expect("below").display().to_string());
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// Makes the run in `dir` a run of a source closure: `closure/Entry.sol` importing
    /// `closure/lib/Lib.sol`, beside `closure.json`, the request naming the entry as its source
    /// and binding the closure's digest.
    fn write_closure(dir: &Path, base: &mut CertifyRequest) -> closure::Closure {
        let files = [
            ("Entry.sol", "import \"./lib/Lib.sol\";\ncontract C is L {}\n"),
            ("lib/Lib.sol", "contract L {}\n"),
        ];
        let sources: Vec<SourceFile> = files
            .iter()
            .map(|(p, b)| SourceFile { path: (*p).into(), sha256: util::sha256(b.as_bytes()) })
            .collect();
        let closure = closure::Closure {
            entry: "Entry.sol".into(),
            source_closure_sha256: solar_certify_schema::manifest::closure_sha256(&sources, &[])
                .expect("a digest"),
            sources,
            remappings: vec![],
        };
        for (p, b) in files {
            util::write(&dir.join("closure").join(p), b).expect("write");
        }
        util::write(&dir.join("closure.json"), closure.write()).expect("write");
        base.source =
            SourceFile { path: "closure/Entry.sol".into(), sha256: closure.sources[0].sha256 };
        base.source_closure_sha256 = Some(closure.source_closure_sha256);
        closure
    }

    /// A mutant of a source closure run holds the whole closure beside its request, as Lean reads
    /// it from there, and binds the run's digest.
    #[test]
    fn closure_mutants_carry_the_closure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let evm = evm_stage();
        let mut base = run_dir(dir.path(), &[("Sched.json", StageKind::Sched, None, &evm)]);
        let closure = write_closure(dir.path(), &mut base);
        let edited = Mutation::AddSub.apply(&evm, None).expect("a site");
        let request =
            write_mutant(dir.path(), &base, Mutation::AddSub, "Sched.json", &edited, &the_table())
                .expect("written");
        assert_eq!(request.source_closure_sha256, Some(closure.source_closure_sha256));
        let out = dir.path().join(mutant_dir(Mutation::AddSub));
        let (copied, _) = closure::check(&out).expect("an intact closure");
        assert_eq!(copied, closure);
        assert_data_eq!(
            files_under(&out).join(" "),
            str![
                "closure.json closure/Entry.sol closure/lib/Lib.sol facts/C/interface.json gen/C/Sched.json gen/C/stages.json pins.json"
            ]
        );
    }

    /// A control's module budgets are the run's, each under the control's own module root, where
    /// Lean names the control's module of each of the run's; one outside the run's root is the
    /// driver's failure.
    #[test]
    fn mutants_move_module_budgets_under_their_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let evm3 = evm_stage();
        let mut base = run_dir(dir.path(), &[("Evm3.json", StageKind::Evm, None, &evm3)]);
        let budget = Budget { heartbeats: 8_000_000, max_rec_depth: 50_000 };
        base.lean.budgets.insert("entry_1.Proofs.Runs.Evm3".into(), budget);
        let edited = Mutation::AddSub.apply(&evm3, None).expect("a site");
        let table = the_table();
        let req = write_mutant(dir.path(), &base, Mutation::AddSub, "Evm3.json", &edited, &table)
            .expect("mutant");
        let mut lines: Vec<String> = req.lean.budgets.keys().cloned().collect();
        base.lean.budgets.insert("entry_10.Final".into(), budget);
        let e = write_mutant(dir.path(), &base, Mutation::AddSub, "Evm3.json", &edited, &table);
        lines.push(e.expect_err("outside the run's root").to_string());
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
entry_1.Negative.evm_add_sub.Proofs.Runs.Evm3
the budget of entry_10.Final is outside the run's modules (entry_1.<...>), so the negative control evm-add-sub has no module for it
"#]]
        );
    }

    #[test]
    fn mutant_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mir1, mir2) = mir_pair();
        let evm3 = evm_stage();
        let base = run_dir(
            dir.path(),
            &[
                ("Mir1.json", StageKind::Mir, None, &mir1),
                ("Mir2.json", StageKind::Mir, Some("Mir1.json"), &mir2),
                ("Evm3.json", StageKind::Evm, Some("Mir2.json"), &evm3),
            ],
        );
        // The names `-Zemit-lean-stages` writes, which Lean names the stage modules from.
        let exported = |f: &str| {
            let stem = f.strip_suffix(".json").unwrap_or_default();
            let numbered = |p: &str| {
                stem.strip_prefix(p)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            };
            stem == "Stage0" || stem == "Sched" || numbered("Mir") || numbered("Evm")
        };
        let run_files = files_under(dir.path());
        let snapshot = |rel: &str| util::read(&dir.path().join(rel)).expect("read");
        let originals: Vec<Vec<u8>> = run_files.iter().map(|f| snapshot(f)).collect();
        let table = the_table();
        let mut shown = Vec::new();
        for (mutation, file, edited) in [
            (Mutation::AddSub, "Evm3.json", Mutation::AddSub.apply(&evm3, None).expect("a site")),
            (
                Mutation::MirOp,
                "Mir2.json",
                Mutation::MirOp.apply(&mir2, Some(&mir1)).expect("a site"),
            ),
        ] {
            let id = mutation.id();
            let req =
                write_mutant(dir.path(), &base, mutation, file, &edited, &table).expect("mutant");
            let mdir = dir.path().join("negatives").join(id);
            // The request names its documents as the run's does, its report beside it.
            let paths: Vec<&str> = req.documents.iter().map(|d| d.path.as_str()).collect();
            let base_paths: Vec<&str> = base.documents.iter().map(|d| d.path.as_str()).collect();
            assert_eq!(paths, base_paths, "{id}");
            assert_eq!(
                (req.report.as_str(), req.source.path.as_str()),
                ("lean_report.json", "C.sol")
            );
            assert_eq!(req.negative.as_ref().map(|n| n.id.as_str()), Some(id));
            // Every document the request names checks in the mutant's directory, and only the
            // manifest's digest differs from the run's.
            for (d, b) in req.documents.iter().zip(&base.documents) {
                assert_eq!(util::sha256_file(&mdir.join(&d.path)).expect("digest"), d.sha256);
                assert_eq!(d.sha256 == b.sha256, d.kind != Kind::StageManifest, "{}", d.path);
            }
            assert_eq!(util::read(&mdir.join("C.sol")).expect("read"), snapshot("C.sol"));
            // The manifest names exported stage names only, the edited one under its own name with
            // a new digest, every other stage the run's bytes.
            let m = StageManifest::read(
                &util::read_to_string(&mdir.join("gen/C/stages.json")).expect("read"),
            )
            .expect("manifest");
            let original = StageManifest::read(
                &String::from_utf8(snapshot("gen/C/stages.json")).expect("utf-8"),
            )
            .expect("manifest");
            for (e, o) in m.stages.iter().zip(&original.stages) {
                assert_eq!(e.file, o.file);
                assert!(exported(&e.file), "{}", e.file);
                let bytes = util::read(&mdir.join("gen/C").join(&e.file)).expect("read");
                assert_eq!(util::sha256(&bytes), e.sha256, "{}", e.file);
                if e.file == file {
                    assert_ne!(e.sha256, o.sha256, "{}", e.file);
                    assert_eq!(
                        Stage::read(&String::from_utf8(bytes).expect("utf-8")).expect("stage"),
                        edited
                    );
                } else {
                    assert_eq!(bytes, snapshot(&format!("gen/C/{}", e.file)), "{}", e.file);
                    assert_eq!(e, o);
                }
            }
            assert_eq!(m.stages.len(), original.stages.len());
            let mut rest = original;
            rest.stages.clear();
            let mut mrest = m;
            mrest.stages.clear();
            assert_eq!(mrest, rest, "the manifest differs only in its stages");
            shown.push(format!("{id}: {}", files_under(&mdir).join(" ")));
        }
        // The run's own files are as they were.
        let after: Vec<String> =
            files_under(dir.path()).into_iter().filter(|f| !f.starts_with("negatives/")).collect();
        assert_eq!(after, run_files);
        for (f, bytes) in run_files.iter().zip(&originals) {
            assert_eq!(&snapshot(f), bytes, "{f}");
        }
        assert_data_eq!(
            shown.join("\n"),
            str![[r#"
evm-add-sub: C.sol facts/C/interface.json gen/C/Evm3.json gen/C/Mir1.json gen/C/Mir2.json gen/C/stages.json pins.json
mir-wrote-op: C.sol facts/C/interface.json gen/C/Evm3.json gen/C/Mir1.json gen/C/Mir2.json gen/C/stages.json pins.json
"#]]
        );
        let e = write_mutant(dir.path(), &base, Mutation::AddSub, "Nope.json", &evm3, &table)
            .expect_err("no such stage");
        assert_data_eq!(e.to_string(), str!["the stage manifest has no stage Nope.json"]);
    }

    #[test]
    fn mutant_refusals() {
        let table = the_table();
        let evm = evm_stage();
        let edited = Mutation::AddSub.apply(&evm, None).expect("a site");
        let mut lines = Vec::new();
        let mut case = |what: &str, edit: &dyn Fn(&Path, &mut CertifyRequest)| {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut base = run_dir(dir.path(), &[("Sched.json", StageKind::Sched, None, &evm)]);
            edit(dir.path(), &mut base);
            let file =
                if what.starts_with("an old") { "Sched.evm-add-sub.json" } else { "Sched.json" };
            let got = write_mutant(dir.path(), &base, Mutation::AddSub, file, &edited, &table);
            let shown = got.map(|_| "written".to_string()).unwrap_or_else(|e| e.to_string());
            lines.push(format!(
                "{what}: {}",
                shown.replace(&dir.path().display().to_string(), "<run>")
            ));
        };
        case("an old mutant's stage", &|dir, base| {
            // The manifest of an earlier mutant, naming its stage by the old name.
            let text = util::read_to_string(&dir.join("gen/C/stages.json")).expect("read");
            let text = text.replace("\"Sched.json\"", "\"Sched.evm-add-sub.json\"");
            std::fs::rename(dir.join("gen/C/Sched.json"), dir.join("gen/C/Sched.evm-add-sub.json"))
                .expect("rename");
            util::write(&dir.join("gen/C/stages.json"), &text).expect("write");
            base.documents[0].sha256 = util::sha256(text.as_bytes());
        });
        case("a changed stage", &|dir, _| {
            util::write(&dir.join("gen/C/Sched.json"), "{}").expect("write");
        });
        case("a changed manifest", &|dir, _| {
            util::write(&dir.join("gen/C/stages.json"), "{}").expect("write");
        });
        case("a changed document", &|dir, _| {
            util::write(&dir.join("pins.json"), "{}").expect("write");
        });
        case("a missing source", &|dir, _| {
            std::fs::remove_file(dir.join("C.sol")).expect("remove");
        });
        case("a document outside the request's directory", &|_, base| {
            base.documents[1].path = "../interface.json".into();
        });
        case("an edit that changes nothing", &|dir, base| {
            let text = Envelope::new(Mutation::AddSub.apply(&evm_stage(), None).expect("a site"))
                .to_json_compact();
            util::write(&dir.join("gen/C/Sched.json"), &text).expect("write");
            let manifest = util::read_to_string(&dir.join("gen/C/stages.json")).expect("read");
            let mut m = StageManifest::read(&manifest).expect("manifest");
            m.stages[0].sha256 = util::sha256(text.as_bytes());
            let manifest = m.write();
            util::write(&dir.join("gen/C/stages.json"), &manifest).expect("write");
            base.documents[0].sha256 = util::sha256(manifest.as_bytes());
        });
        case("a source closure run without its closure", &|_, base| {
            base.source_closure_sha256 = Some(Sha256::default());
        });
        case("a source closure of another digest", &|dir, base| {
            write_closure(dir, base);
            base.source_closure_sha256 = Some(Sha256::default());
        });
        case("a changed closure file", &|dir, base| {
            write_closure(dir, base);
            util::write(&dir.join("closure/lib/Lib.sol"), "contract M {}\n").expect("write");
        });
        case("a source closure run", &|dir, base| {
            write_closure(dir, base);
        });
        case("the run as written", &|_, _| {});
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
an old mutant's stage: the stage manifest names Sched.evm-add-sub.json, not a stage -Zemit-lean-stages writes
a changed stage: <run>/gen/C/Sched.json has SHA-256 [..], not the [..] the run names
a changed manifest: <run>/gen/C/stages.json has SHA-256 [..], not the [..] the run names
a changed document: <run>/pins.json has SHA-256 [..], not the [..] the run names
a missing source: reading <run>/C.sol: [..]
a document outside the request's directory: the request names "../interface.json", not a path below its directory, which a mutant's directory cannot hold
an edit that changes nothing: the mutant evm-add-sub leaves Sched.json as it is
a source closure run without its closure: <run> holds no closure.json
a source closure of another digest: the run's closure has the digest d717d686a84f40239c8262aea2fe2551b5b288c9e9e3a9a947eab3b942ba9df2, not the 0000000000000000000000000000000000000000000000000000000000000000 its request binds
a changed closure file: the source closure is refused: closure/lib/Lib.sol has SHA-256 0ee22a848c264ef7f1d07f85ff2c4799e1a535efcbfd424a985de7ee0eafc5e1, not the listed b0084dc6dc18378db5024288bbecee503af3db333e8da91ffc3695093ad9c58c
a source closure run: written
the run as written: written
"#]]
        );
    }

    /// Each mutant's assembly certificates name its own copy of the stage and its bytecode, so Lean
    /// reaches the mutant's checks rather than refusing the run's certificate at `asm_target`.
    #[test]
    fn mutants_bind_their_asm_certs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let digest = |s: &str| util::sha256(s.as_bytes());
        // The ERC20-like export of certify-infer's underflow test, which most EVM IR mutations
        // edit.
        let token = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-infer/tests/underflow/erc20_like_Token/Evm6.json");
        let stage = Stage::read(&util::read_to_string(&token).expect("read")).expect("a stage");
        let stage_text = Envelope::new(stage.clone()).to_json_compact();
        util::write(&dir.path().join("gen/Evm6.json"), &stage_text).expect("write");
        let manifest = StageManifest {
            contract: "C".into(),
            namespace: "Gen.C".into(),
            sources: vec![SourceFile { path: "C.sol".into(), sha256: Sha256::default() }],
            compiler: Compiler {
                version: "0.3.1".into(),
                commit: None,
                tree_clean: true,
                binary_sha256: Sha256::default(),
                profile: "release".into(),
            },
            arguments: vec![],
            evm_version: "osaka".into(),
            optimization: "gas".into(),
            stages: vec![StageEntry {
                file: "Evm6.json".into(),
                sha256: digest(&stage_text),
                definition: "evm6".into(),
                kind: StageKind::Evm,
                index: 6,
                pass: "legalize-revert".into(),
                pass_run: 0,
                previous: None,
            }],
            bytecode: Bytecode { hex: Hex(vec![0x00]), sha256: digest("bytecode"), code_end: 1 },
            data: vec![],
            immutables: vec![],
            remappings: vec![],
            source_closure_sha256: None,
        };
        let manifest_text = manifest.clone().write();
        util::write(&dir.path().join("gen/stages.json"), &manifest_text).expect("write");
        util::write(&dir.path().join("C.sol"), "contract C {}\n").expect("write");
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../certify-schema/tests/fixtures");
        let mut documents = vec![DocumentRef {
            kind: Kind::StageManifest,
            path: "gen/stages.json".into(),
            sha256: digest(&manifest_text),
        }];
        let mut runs = Vec::new();
        for (fixture, path) in [
            ("asm_cert.json", "asm_cert.json"),
            ("asm_cert_run_contexts.json", "asm_cert_contexts.json"),
        ] {
            let text = util::read_to_string(&fixtures.join(fixture)).expect("read");
            let mut cert = AsmCert::read(&text).expect("a cert");
            cert.stage = "Evm6.json".into();
            cert.stage_sha256 = digest(&stage_text);
            cert.bytecode_sha256 = manifest.bytecode.sha256;
            let text = cert.clone().write();
            util::write(&dir.path().join(path), &text).expect("write");
            documents.push(DocumentRef {
                kind: Kind::AsmCert,
                path: path.into(),
                sha256: digest(&text),
            });
            runs.push((path, cert, text));
        }
        let base = CertifyRequest {
            name: "entry_1".into(),
            contract: "C".into(),
            module: "Certified.entry_1".into(),
            tier: Tier::Compiled,
            source: SourceFile { path: "C.sol".into(), sha256: digest("contract C {}\n") },
            source_closure_sha256: None,
            documents,
            constructor_args: vec![],
            lean: LeanOptions::new(200000, None),
            report: "report.json".into(),
            succeeds_witness: None,
            routes: vec![],
            any_caller: false,
            constructor_widths: vec![],
            negative: None,
        };
        let table = lean_table();
        let mut lines = Vec::new();
        for &m in Mutation::ALL {
            let Ok(edited) = m.apply(&stage, m.needs_input().then_some(&stage)) else { continue };
            let req =
                write_mutant(dir.path(), &base, m, "Evm6.json", &edited, &table).expect("mutant");
            let mdir = dir.path().join(mutant_dir(m));
            let m_path = mdir.join(&req.documents[0].path);
            let mutant_manifest =
                StageManifest::read(&util::read_to_string(&m_path).expect("read"))
                    .expect("manifest");
            let entry = &mutant_manifest.stages[0];
            for (doc, (run_path, run, _)) in req.documents[1..].iter().zip(&runs) {
                assert_eq!(doc.path, *run_path);
                let text = util::read_to_string(&mdir.join(&doc.path)).expect("read");
                assert_eq!(digest(&text), doc.sha256);
                let cert = AsmCert::read(&text).expect("a cert");
                assert_eq!(cert.bytecode_sha256, mutant_manifest.bytecode.sha256);
                // The certificate is the run's but for the stage it names.
                let rebound = AsmCert {
                    stage: cert.stage.clone(),
                    stage_sha256: cert.stage_sha256,
                    ..run.clone()
                };
                assert_eq!(cert, rebound);
                lines.push(format!(
                    "{m}: {run_path}: names {}, its own digest {}, the run's {}",
                    cert.stage,
                    cert.stage == entry.file && cert.stage_sha256 == entry.sha256,
                    cert.stage_sha256 == run.stage_sha256,
                ));
            }
        }
        // The run's certificates are untouched.
        for (path, _, text) in &runs {
            assert_eq!(&util::read_to_string(&dir.path().join(path)).expect("read"), text);
        }
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
evm-add-sub: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-add-sub: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-no-callvalue-check: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-no-callvalue-check: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-no-overflow-check: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-no-overflow-check: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-no-log: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-no-log: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-no-keccak: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-no-keccak: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-log-topic: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-log-topic: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-log-offset: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-log-offset: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-mapping-key: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-mapping-key: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-mapping-slot: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-mapping-slot: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-nested-mapping-key: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-nested-mapping-key: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
evm-log-swap-topics: asm_cert.json: names Evm6.json, its own digest true, the run's false
evm-log-swap-topics: asm_cert_contexts.json: names Evm6.json, its own digest true, the run's false
"#]]
        );

        // A certificate naming a stage the manifest lacks is refused.
        let mut cert = runs[0].1.clone();
        cert.stage = "Evm9.json".into();
        let text = cert.write();
        util::write(&dir.path().join("asm_cert.json"), &text).expect("write");
        let mut bad = base;
        bad.documents[1].sha256 = digest(&text);
        let edited = Mutation::AddSub.apply(&stage, None).expect("a site");
        let e = write_mutant(dir.path(), &bad, Mutation::AddSub, "Evm6.json", &edited, &table)
            .expect_err("no such stage")
            .to_string();
        assert!(
            e.ends_with(
                "asm_cert.json: names the stage Evm9.json, which the stage manifest does not"
            ),
            "{e}"
        );
    }

    fn fixture(name: &str) -> Stage {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/negatives").join(name);
        Stage::read(&util::read_to_string(&path).expect("read")).expect("a stage")
    }

    /// Each mutation on the exported stages of the fixture tree: edited, or why not.
    #[test]
    fn fixture_stages() {
        let mut out = String::new();
        for name in ["Stage0.json", "Evm6.json"] {
            let stage = fixture(name);
            out.push_str(&format!("{name} ({})\n", stage.program.kind()));
            for m in Mutation::ALL {
                let input = m.needs_input().then_some(&stage);
                let what = match m.apply(&stage, input) {
                    Ok(edited) => {
                        let d = diff(&stage, &edited);
                        format!("{} line(s) changed", d.lines().count())
                    }
                    Err(e) => format!("not applied ({e})"),
                };
                out.push_str(&format!("  {m}: {what}\n"));
            }
        }
        assert_data_eq!(
            out,
            str![[r#"
Stage0.json (mir)
  evm-add-sub: not applied (evm-add-sub: does not edit mir stages)
  evm-sstore-key: not applied (evm-sstore-key: does not edit mir stages)
  evm-no-callvalue-check: not applied (evm-no-callvalue-check: does not edit mir stages)
  evm-no-overflow-check: not applied (evm-no-overflow-check: does not edit mir stages)
  evm-no-log: not applied (evm-no-log: does not edit mir stages)
  evm-no-keccak: not applied (evm-no-keccak: does not edit mir stages)
  evm-log-topic: not applied (evm-log-topic: does not edit mir stages)
  evm-log-offset: not applied (evm-log-offset: does not edit mir stages)
  evm-mapping-key: not applied (evm-mapping-key: does not edit mir stages)
  evm-mapping-slot: not applied (evm-mapping-slot: does not edit mir stages)
  evm-nested-mapping-key: not applied (evm-nested-mapping-key: does not edit mir stages)
  evm-log-swap-topics: not applied (evm-log-swap-topics: does not edit mir stages)
  evm-no-storage-check: not applied (evm-no-storage-check: does not edit mir stages)
  evm-no-all-ones-branch: not applied (evm-no-all-ones-branch: does not edit mir stages)
  evm-mul-add: not applied (evm-mul-add: does not edit mir stages)
  evm-no-narrow-check: not applied (evm-no-narrow-check: does not edit mir stages)
  evm-call-kind: not applied (evm-call-kind: does not edit mir stages)
  evm-no-call-check: not applied (evm-no-call-check: does not edit mir stages)
  evm-jump-table: not applied (evm-jump-table: does not edit mir stages)
  evm-loop-add-sub: not applied (evm-loop-add-sub: does not edit mir stages)
  evm-loop-exit: not applied (evm-loop-exit: does not edit mir stages)
  mir-wrote: not applied (mir-wrote: the stage has no such code)
  mir-wrote-cast: not applied (mir-wrote-cast: the stage has no such code)
  mir-wrote-phi: not applied (mir-wrote-phi: the stage has no such code)
  mir-wrote-op: not applied (mir-wrote-op: the stage has no such code)
  mir-swap-results: not applied (mir-swap-results: the stage has no such code)
  mir-unbound-result: not applied (mir-unbound-result: the stage has no such code)
Evm6.json (evm)
  evm-add-sub: not applied (evm-add-sub: the stage has no such code)
  evm-sstore-key: not applied (evm-sstore-key: the stage has no such code)
  evm-no-callvalue-check: 2 line(s) changed
  evm-no-overflow-check: not applied (evm-no-overflow-check: the stage has no such code)
  evm-no-log: not applied (evm-no-log: the stage has no such code)
  evm-no-keccak: not applied (evm-no-keccak: the stage has no such code)
  evm-log-topic: not applied (evm-log-topic: the stage has no such code)
  evm-log-offset: not applied (evm-log-offset: the stage has no such code)
  evm-mapping-key: not applied (evm-mapping-key: the stage has no such code)
  evm-mapping-slot: not applied (evm-mapping-slot: the stage has no such code)
  evm-nested-mapping-key: not applied (evm-nested-mapping-key: the stage has no such code)
  evm-log-swap-topics: not applied (evm-log-swap-topics: the stage has no such code)
  evm-no-storage-check: not applied (evm-no-storage-check: the stage has no such code)
  evm-no-all-ones-branch: not applied (evm-no-all-ones-branch: the stage has no such code)
  evm-mul-add: not applied (evm-mul-add: the stage has no such code)
  evm-no-narrow-check: not applied (evm-no-narrow-check: the stage has no such code)
  evm-call-kind: not applied (evm-call-kind: the stage has no such code)
  evm-no-call-check: not applied (evm-no-call-check: the stage has no such code)
  evm-jump-table: not applied (evm-jump-table: the stage has no such code)
  evm-loop-add-sub: not applied (evm-loop-add-sub: the stage has no such code)
  evm-loop-exit: not applied (evm-loop-exit: the stage has no such code)
  mir-wrote: not applied (mir-wrote: does not edit evm stages)
  mir-wrote-cast: not applied (mir-wrote-cast: does not edit evm stages)
  mir-wrote-phi: not applied (mir-wrote-phi: does not edit evm stages)
  mir-wrote-op: not applied (mir-wrote-op: does not edit evm stages)
  mir-swap-results: not applied (mir-swap-results: does not edit evm stages)
  mir-unbound-result: not applied (mir-unbound-result: does not edit evm stages)

"#]]
        );
    }

    #[test]
    fn negative_module_names() {
        let names: Vec<String> =
            ["evm-add-sub", "mir-wrote-op", "a.b c", "1st", "_x9", "9-9"].map(module_id).to_vec();
        assert_eq!(names, ["evm_add_sub", "mir_wrote_op", "a_b_c", "n1st", "_x9", "n9_9"]);
        assert_eq!(from_module_id("evm_add_sub"), Some(Mutation::AddSub));
        assert_eq!(from_module_id("evm-add-sub"), None);
        // Every known mutation has a name of its own.
        check_module_ids(Mutation::ALL.iter().map(|m| m.id())).unwrap();
        for m in Mutation::ALL {
            assert_eq!(from_module_id(&module_id(m.id())), Some(*m));
        }
        let refused = check_module_ids(["evm-add-sub", "mir-wrote-op", "evm_add_sub"]);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "negatives evm-add-sub and evm_add_sub both write their Lean modules under Negative/evm_add_sub/"
        );
    }
}
