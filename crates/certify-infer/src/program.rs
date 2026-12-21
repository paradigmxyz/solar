//! The final EVM IR's instructions as the inference reads them, and the layout of its blocks in
//! the runtime bytecode.

use alloy_primitives::U256;
use solar_certify_schema::stage::{
    evm::{Instr, MemoryOp, Op, Program},
    machine::{CallKind, Effect, ImmutableRead},
};
use std::collections::BTreeSet;

/// One instruction, classified the way the assembly checker's fragment sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum I {
    Push(U256),
    Dup(u8),
    Swap(u8),
    /// A stack operation without immediates (`pop`, `add`, `iszero`, `calldatasize`...).
    Stack(&'static str),
    Store,
    Load,
    /// Any other memory operation, by its name.
    Mem(&'static str),
    /// An effect without fields, by its name, and its arity.
    Effect(&'static str, u32),
    Log(u32, u32),
    Env(String, u32),
    Jump(usize),
    Jumpi(usize),
    PushLabel(usize),
    JumpDyn,
    JumpiDyn,
    Stop,
    Ret,
    Revert,
    Invalid,
    JumpTable(Vec<usize>),
    /// Anything else, described for people.
    Other(String),
}

impl I {
    /// The label the instruction's items push, if any.
    pub(crate) fn pushed(&self) -> Option<usize> {
        match *self {
            Self::Jump(t) | Self::Jumpi(t) | Self::PushLabel(t) => Some(t),
            _ => None,
        }
    }

    /// The instruction as the inference's messages name it: its tag and operands, as a tuple.
    pub(crate) fn py_repr(&self) -> String {
        match self {
            Self::Push(v) => format!("('push', {v})"),
            Self::Dup(i) => format!("('dup', {i})"),
            Self::Swap(i) => format!("('swap', {i})"),
            Self::Stack(op) => format!("('stack', '{op}')"),
            Self::Store => "('store',)".to_string(),
            Self::Load => "('load',)".to_string(),
            Self::Mem(op) => format!("('mem', '{op}')"),
            Self::Effect(name, arity) => format!("('effect', '{name}', {arity})"),
            Self::Log(topics, arity) => format!("('log', {topics}, {arity})"),
            Self::Env(name, arity) => format!("('env', '{name}', {arity})"),
            Self::Jump(t) => format!("('jump', {t})"),
            Self::Jumpi(t) => format!("('jumpi', {t})"),
            Self::PushLabel(t) => format!("('pushLabel', {t})"),
            Self::JumpDyn => "('jumpDyn',)".to_string(),
            Self::JumpiDyn => "('jumpiDyn',)".to_string(),
            Self::Stop => "('stop',)".to_string(),
            Self::Ret => "('ret',)".to_string(),
            Self::Revert => "('revert',)".to_string(),
            Self::Invalid => "('other', '.invalid')".to_string(),
            Self::JumpTable(t) => format!("('other', '.jumpTable {t:?}')"),
            Self::Other(s) => format!("('other', '{s}')"),
        }
    }

    /// The items of the instruction (`Assemble.lowerInstr`).
    pub(crate) fn lower_len(&self) -> usize {
        if matches!(self, Self::Jump(_) | Self::Jumpi(_)) { 2 } else { 1 }
    }
}

fn op_name(op: &Op) -> Option<&'static str> {
    Some(match op {
        Op::Eq => "eq",
        Op::Sub => "sub",
        Op::Add => "add",
        Op::Mul => "mul",
        Op::And => "and",
        Op::Or => "or",
        Op::Xor => "xor",
        Op::Iszero => "iszero",
        Op::Not => "not",
        Op::Div => "div",
        Op::Sdiv => "sdiv",
        Op::Mod => "mod",
        Op::Smod => "smod",
        Op::Exp => "exp",
        Op::Addmod => "addmod",
        Op::Mulmod => "mulmod",
        Op::Signextend => "signextend",
        Op::Lt => "lt",
        Op::Gt => "gt",
        Op::Slt => "slt",
        Op::Sgt => "sgt",
        Op::Byte => "byte",
        Op::Shl => "shl",
        Op::Shr => "shr",
        Op::Sar => "sar",
        Op::Clz => "clz",
        Op::Calldatasize => "calldatasize",
        Op::Returndatasize => "returndatasize",
        Op::Pop => "pop",
        Op::Push { .. } | Op::Dup { .. } | Op::Swap { .. } | Op::Exchange { .. } => return None,
    })
}

fn effect_name(e: &Effect) -> Option<&'static str> {
    Some(match e {
        Effect::Mload => "mload",
        Effect::Mstore => "mstore",
        Effect::Mstore8 => "mstore8",
        Effect::Msize => "msize",
        Effect::Sload => "sload",
        Effect::Sstore => "sstore",
        Effect::Tload => "tload",
        Effect::Tstore => "tstore",
        Effect::Calldataload => "calldataload",
        Effect::Calldatasize => "calldatasize",
        Effect::Callvalue => "callvalue",
        Effect::Caller => "caller",
        Effect::Address => "address",
        Effect::Returndatasize => "returndatasize",
        Effect::Keccak256 => "keccak256",
        Effect::Calldatacopy => "calldatacopy",
        Effect::Mcopy => "mcopy",
        Effect::Returndatacopy => "returndatacopy",
        Effect::Gas => "gas",
        Effect::Codecopy => "codecopy",
        Effect::Create => "create",
        Effect::Create2 => "create2",
        Effect::Log { .. }
        | Effect::Env { .. }
        | Effect::Call { .. }
        | Effect::Immutable { .. } => {
            return None;
        }
    })
}

/// An effect with fields as the Lean stage text writes it, for messages.
fn lean_effect(e: &Effect) -> String {
    match e {
        Effect::Call { kind } => {
            let kind = match kind {
                CallKind::Call => "call",
                CallKind::Callcode => "callcode",
                CallKind::Delegatecall => "delegatecall",
                CallKind::Staticcall => "staticcall",
            };
            format!(".call .{kind}")
        }
        Effect::Immutable { id, bytes, read } => {
            let read = match read {
                ImmutableRead::Word => ".word".to_string(),
                ImmutableRead::SignExtend { byte } => format!("(.signExtend {byte})"),
                ImmutableRead::ShiftLeft { bits } => format!("(.shiftLeft {bits})"),
            };
            format!(".immutable {id} {bytes} {read}")
        }
        e => format!("{e:?}"),
    }
}

fn classify(i: &Instr) -> I {
    let t = |t: &u32| *t as usize;
    match i {
        Instr::Op { op: MemoryOp::Stack { op } } => match op {
            Op::Push { value } => I::Push(value.0),
            Op::Dup { index } => I::Dup(*index),
            Op::Swap { index } => I::Swap(*index),
            Op::Exchange { first, second } => {
                I::Other(format!(".op (.stack (.exchange {} {}))", first.get(), second.get()))
            }
            op => I::Stack(op_name(op).expect("an operation without immediates")),
        },
        Instr::Op { op: MemoryOp::Store } => I::Store,
        Instr::Op { op: MemoryOp::Load } => I::Load,
        Instr::Op { op: MemoryOp::StoreByte } => I::Mem("storeByte"),
        Instr::Op { op: MemoryOp::Size } => I::Mem("size"),
        Instr::Op { op: MemoryOp::Copy } => I::Mem("copy"),
        Instr::Op { op: MemoryOp::Hash } => I::Mem("hash"),
        Instr::Effect { effect: Effect::Log { topics }, arity } => I::Log(*topics, *arity),
        Instr::Effect { effect: Effect::Env { name }, arity } => I::Env(name.clone(), *arity),
        Instr::Effect { effect, arity } => match effect_name(effect) {
            Some(name) => I::Effect(name, *arity),
            None => I::Other(format!(".effect ({}) {arity}", lean_effect(effect))),
        },
        Instr::Jump { target } => I::Jump(t(target)),
        Instr::Jumpi { target } => I::Jumpi(t(target)),
        Instr::PushLabel { target } => I::PushLabel(t(target)),
        Instr::JumpDyn => I::JumpDyn,
        Instr::JumpiDyn => I::JumpiDyn,
        Instr::JumpTable { targets } => I::JumpTable(targets.iter().map(t).collect()),
        Instr::Stop => I::Stop,
        Instr::Ret => I::Ret,
        Instr::Revert => I::Revert,
        Instr::Invalid => I::Invalid,
    }
}

/// The program's blocks, each a list of classified instructions.
pub(crate) fn blocks(program: &Program) -> Vec<Vec<I>> {
    program.blocks.iter().map(|b| b.instrs.iter().map(classify).collect()).collect()
}

/// The labels pushed as return addresses, in order of first appearance.
pub(crate) fn return_labels(blocks: &[Vec<I>]) -> Vec<usize> {
    let mut rets = Vec::new();
    for i in blocks.iter().flatten() {
        if let I::PushLabel(t) = *i
            && !rets.contains(&t)
        {
            rets.push(t);
        }
    }
    rets
}

/// The code's instructions linearly: (pc, opcode).
fn decode(code: &[u8]) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let op = code[pc];
        let width = if (0x60..=0x7f).contains(&op) { (op - 0x5f) as usize } else { 0 };
        out.push((pc, op));
        pc += 1 + width;
    }
    out
}

/// Whether the block's last instruction is dropped by the assembler: a jump to the next block, or
/// a stop at the end of the program.
pub(crate) fn dropped(blocks: &[Vec<I>], b: usize, k: usize) -> bool {
    let instrs = &blocks[b];
    k + 1 == instrs.len()
        && match instrs[k] {
            I::Jump(t) => t == b + 1,
            I::Stop => b + 1 == blocks.len(),
            _ => false,
        }
}

/// The blocks' placement in the bytecode.
pub(crate) struct Layout {
    /// The final branches the assembler turned around.
    pub(crate) turned: Vec<usize>,
    /// Each block's offset (0 for an unlabelled one).
    pub(crate) offsets: Vec<u64>,
    /// The blocks that start at a `JUMPDEST`.
    pub(crate) labelled: BTreeSet<usize>,
}

/// The turned blocks and each labelled block's offset, matched against the code.
pub(crate) fn layout(blocks: &[Vec<I>], code: &[u8]) -> Result<Layout, String> {
    match_layout(blocks, code, None)
}

/// Recover explicit transfers to the next block. At -Onone, `jump_falls_through` keeps
/// the instruction of an internal call. Its function-entry metadata isn't in the stage
/// document; look for PUSH next; JUMP immediately before next's JUMPDEST instead.
/// The Lean byte walk and stack checker still check the whole proposed layout.
pub(crate) fn explicit_transfers(program: &Program, code: &[u8]) -> Result<Program, String> {
    let mut retained = Vec::new();
    match_layout(&blocks(program), code, Some(&mut retained))?;
    let mut view = program.clone();
    for b in retained {
        // The last jump now emits its items. Its unreachable fallthrough is elided.
        // `Universal.Layout.block_view` proves this view preserves every machine step.
        let instrs = &mut view.blocks[b].instrs;
        instrs.push(instrs.last().expect("a retained jump").clone());
    }
    Ok(view)
}

fn jumps_to_successor(code: &[u8], ops: &[(usize, u8)]) -> bool {
    let &[(pc, 0x60..=0x7f), (jump, 0x56), (dest, 0x5b), ..] = ops else {
        return false;
    };
    U256::from_be_slice(&code[pc + 1..jump]) == U256::from(dest)
}

fn match_layout(
    blocks: &[Vec<I>],
    code: &[u8],
    mut retained: Option<&mut Vec<usize>>,
) -> Result<Layout, String> {
    let n = blocks.len();
    let final_branch = |b: usize| {
        let instrs = &blocks[b];
        let len = instrs.len();
        (len >= 2 && matches!(instrs[len - 1], I::Jump(_)) && instrs[len - 2] == I::Jumpi(b + 1))
            .then_some(())
    };
    let candidates: BTreeSet<usize> = (0..n).filter(|&b| final_branch(b).is_some()).collect();
    // Labels every layout pushes: all but a candidate's final jumpi (b + 1), which only an
    // unturned branch pushes.
    let mut labelled = BTreeSet::new();
    for (b, instrs) in blocks.iter().enumerate() {
        for (k, i) in instrs.iter().enumerate() {
            if dropped(blocks, b, k) || (candidates.contains(&b) && k + 2 == instrs.len()) {
                continue;
            }
            if let Some(t) = i.pushed() {
                labelled.insert(t);
            }
        }
    }
    let ops = decode(code);
    let mut pos = 0;
    let take = |pos: &mut usize, count: usize| {
        if *pos + count > ops.len() {
            return Err("the bytecode ends before the final EVM IR's items".to_string());
        }
        *pos += count;
        Ok(())
    };
    let (mut turned, mut offsets) = (Vec::new(), vec![0; n]);
    for (b, instrs) in blocks.iter().enumerate() {
        if labelled.contains(&b) {
            if pos >= ops.len() || ops[pos].1 != 0x5b {
                return Err(format!("block {b}'s label is not at a JUMPDEST"));
            }
            offsets[b] = ops[pos].0 as u64;
            take(&mut pos, 1)?;
        }
        for (k, i) in instrs.iter().enumerate() {
            if candidates.contains(&b) && k + 2 == instrs.len() {
                if pos < ops.len() && ops[pos].1 == 0x15 {
                    turned.push(b);
                    take(&mut pos, 3)?;
                } else {
                    labelled.insert(b + 1);
                    take(&mut pos, 2)?;
                    take(&mut pos, 2)?;
                }
                break;
            }
            if dropped(blocks, b, k) {
                if let Some(kept) = &mut retained
                    && matches!(i, I::Jump(_))
                    && jumps_to_successor(code, &ops[pos..])
                {
                    kept.push(b);
                    labelled.insert(b + 1);
                    take(&mut pos, 2)?;
                }
                break;
            }
            take(&mut pos, i.lower_len())?;
        }
    }
    Ok(Layout { turned, offsets, labelled })
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::stage::evm::Block;

    #[test]
    fn explicit_call_layout() {
        let p = Program {
            blocks: vec![
                Block { label: 10, instrs: vec![Instr::Jump { target: 1 }] },
                Block { label: 99, instrs: vec![Instr::Stop] },
            ],
        };
        // Implicit successor, explicit successor, padded PUSH, bad offset, wrong opcode.
        let cases: &[&[u8]] = &[
            &[],
            &[0x60, 3, 0x56, 0x5b],
            &[0x61, 0, 4, 0x56, 0x5b],
            &[0x60, 2, 0x56, 0x5b],
            &[0x60, 3, 0x57, 0x5b],
        ];
        let mut rows = Vec::new();
        for code in cases {
            let view = explicit_transfers(&p, code).unwrap();
            let layout = layout(&blocks(&view), code).unwrap();
            rows.push((view.blocks[0].instrs.len(), layout.offsets));
        }
        assert_data_eq!(
            format!("{rows:?}"),
            str!["[(1, [0, 0]), (2, [0, 3]), (2, [0, 4]), (1, [0, 0]), (1, [0, 0])]"]
        );
    }
}
