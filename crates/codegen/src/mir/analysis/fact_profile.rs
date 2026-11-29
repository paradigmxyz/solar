//! Opt-in log of integer-fact queries for offline transformer synthesis.
//!
//! With `SOLAR_FACT_PROFILE=<dir>` set, every consumer decision that asks an integer analysis a
//! question appends one JSON line to `<dir>/<pid>.jsonl`: the consumer, the predicate and its
//! constant, the analysis's answer, and the backward SSA slice the analysis may explore from the
//! queried value. The slice keeps SSA sharing, stops at the analysis's depth and at operations
//! without pure integer semantics, and records each leaf's facts as the analysis sees them: its
//! type width, an opcode's declared result width, or a range the caller supplies. The offline
//! synthesis in `scripts/evm-rules/facts.py` computes the best outputs for these slices.

use crate::{
    backend::evm::{op, select::InstKindOpcode},
    mir::{
        ArithmeticKind, BlockId, CheckedOp, Function, InstId, InstKind, Semantics, Value, ValueId,
        analysis::{
            CfgInfo,
            integers::{int_facts_with, integer_bits, integer_mask},
        },
    },
};
use alloy_primitives::U256;
use solar_data_structures::{
    index::IndexVec,
    map::{FxBuildHasher, FxHashMap, FxHashSet},
};
use std::{
    fmt::Write as _,
    hash::BuildHasher as _,
    io::Write as _,
    sync::{Mutex, OnceLock},
};

/// The question a consumer asks about the queried values.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Pred {
    /// Every value of the root is at most the constant.
    Ule(U256),
    /// Every value of the root is at least the constant.
    Uge(U256),
    /// The root is a constant boolean; the answer is that constant.
    Truth,
    /// The first root is always below the second.
    Lt,
    /// The root's operation never wraps.
    NoWrap,
}

/// The largest slice a log line records.
const MAX_NODES: usize = 96;

/// The log file and the hashes of the lines it already holds.
type Sink = Mutex<(std::fs::File, FxHashSet<u64>)>;

fn sink() -> Option<&'static Sink> {
    static SINK: OnceLock<Option<Sink>> = OnceLock::new();
    SINK.get_or_init(|| {
        let dir = std::env::var_os("SOLAR_FACT_PROFILE")?;
        std::fs::create_dir_all(&dir).ok()?;
        let path = std::path::Path::new(&dir).join(format!("{}.jsonl", std::process::id()));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
        Some(Mutex::new((file, FxHashSet::default())))
    })
    .as_ref()
}

/// Returns whether profiling is on.
#[inline]
pub(crate) fn enabled() -> bool {
    sink().is_some()
}

/// While alive, nested queries are not logged on their own.
pub(crate) struct Outermost(());

impl Drop for Outermost {
    fn drop(&mut self) {
        NESTED.set(false);
    }
}

thread_local! {
    static NESTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Returns a guard when profiling is on and no logged query is running on this thread.
pub(crate) fn outermost() -> Option<Outermost> {
    (enabled() && !NESTED.replace(true)).then_some(Outermost(()))
}

/// Logs one consumer decision about `roots`, explored to `depth`.
pub(crate) fn log(
    func: &Function,
    consumer: &dyn std::fmt::Display,
    roots: &[ValueId],
    depth: u32,
    pred: Pred,
    answer: Option<bool>,
    facts: &dyn Fn(ValueId) -> Option<(U256, U256)>,
) {
    let Some(sink) = sink() else { return };
    let mut slicer = Slicer {
        func,
        facts,
        nodes: Vec::new(),
        index: FxHashMap::default(),
        depths: FxHashMap::default(),
        cycles: FxHashMap::default(),
        dominance: None,
    };
    // The slice may explore more than the analysis did, never less, so a missing leaf fact
    // cannot pass for a precise answer.
    let mut budget = MAX_NODES as u32;
    for &root in roots {
        slicer.explore(root, depth, &mut budget);
    }
    let roots = roots.iter().map(|&root| slicer.visit(root)).collect::<Vec<_>>();
    let mut line = String::new();
    let _ = write!(line, "{{\"q\":\"{consumer}\",\"fn\":\"{}\",\"p\":", func.name);
    let _ = match pred {
        Pred::Ule(c) => write!(line, "[\"ule\",\"{c:#x}\"]"),
        Pred::Uge(c) => write!(line, "[\"uge\",\"{c:#x}\"]"),
        Pred::Truth => write!(line, "[\"truth\"]"),
        Pred::Lt => write!(line, "[\"lt\"]"),
        Pred::NoWrap => write!(line, "[\"nowrap\"]"),
    };
    let _ = match answer {
        Some(answer) => write!(line, ",\"ans\":{answer}"),
        None => write!(line, ",\"ans\":null"),
    };
    let _ = write!(line, ",\"d\":{depth},\"r\":{roots:?},\"n\":[");
    for (i, node) in slicer.nodes.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        line.push_str(node);
    }
    line.push_str("]}\n");
    // A repeated line is logged as its hash, so counts survive without the slice.
    let hash = FxBuildHasher.hash_one(&line);
    let mut sink = sink.lock().unwrap();
    let (file, seen) = &mut *sink;
    let _ = if seen.insert(hash) {
        file.write_all(format!("{{\"h\":\"{hash:x}\",{}", &line[1..]).as_bytes())
    } else {
        file.write_all(format!("#{hash:x}\n").as_bytes())
    };
}

struct Slicer<'a> {
    func: &'a Function,
    facts: &'a dyn Fn(ValueId) -> Option<(U256, U256)>,
    nodes: Vec<String>,
    index: FxHashMap<ValueId, usize>,
    depths: FxHashMap<ValueId, u32>,
    cycles: FxHashMap<ValueId, usize>,
    /// The dominator tree and instruction blocks, built for the first phi.
    dominance: Option<(CfgInfo, IndexVec<InstId, Option<BlockId>>)>,
}

impl Slicer<'_> {
    /// Records the most remaining depth at which the analysis reaches each value from `value`,
    /// so that a value shared by a short and a long path is expanded as far as the longer one
    /// reaches. Each expansion counts against the budget.
    fn explore(&mut self, value: ValueId, depth: u32, budget: &mut u32) {
        if self.func.value_u256(value).is_some() {
            return;
        }
        if self.depths.get(&value).is_some_and(|&seen| seen >= depth) {
            return;
        }
        self.depths.insert(value, depth);
        let Some(remaining) = budget.checked_sub(1).filter(|_| depth > 0) else { return };
        *budget = remaining;
        if let Some((_, operands, _)) = self.interior(value) {
            for operand in operands {
                self.explore(operand, depth - 1, budget);
            }
        }
    }

    /// The modeled operation of `value`, its operands, and extra JSON fields.
    fn interior(&self, value: ValueId) -> Option<(String, Vec<ValueId>, String)> {
        let Value::Inst(inst) = self.func.value(value) else { return None };
        let kind = &self.func.inst(*inst).kind;
        match kind.semantics()? {
            Semantics::Opcode(name, operands)
                if kind
                    .evm_opcode()
                    .and_then(op::definition)
                    .is_some_and(|def| def.traits.contains(op::OpcodeTraits::PURE)) =>
            {
                Some((name.to_string(), operands.to_vec(), String::new()))
            }
            Semantics::Word(operand) => Some(("word".into(), vec![operand], String::new())),
            Semantics::LowBits(operand, bits) => {
                Some(("low_bits".into(), vec![operand], format!(",\"x\":[{bits}]")))
            }
            Semantics::SignExtend(operand, from, to) => {
                Some(("sext".into(), vec![operand], format!(",\"x\":[{from},{to}]")))
            }
            Semantics::NotEqual(a, b) => Some(("ne".into(), vec![a, b], String::new())),
            Semantics::Select(c, a, b) => Some(("select".into(), vec![c, a, b], String::new())),
            Semantics::Phi(incoming) if !incoming.is_empty() => Some((
                "phi".into(),
                incoming.iter().map(|&(_, value)| value).collect(),
                String::new(),
            )),
            Semantics::Checked(
                op @ (CheckedOp::Add | CheckedOp::Sub | CheckedOp::Mul),
                ArithmeticKind::Unsigned(bits),
                lhs,
                rhs,
            ) => Some((
                format!("checked_{}", format!("{op:?}").to_lowercase()),
                vec![lhs, rhs],
                format!(",\"x\":[{bits}]"),
            )),
            _ => None,
        }
    }

    fn visit(&mut self, value: ValueId) -> usize {
        if let Some(&index) = self.index.get(&value) {
            return index;
        }
        let func = self.func;
        let width = integer_bits(func, value).min(256);
        let index = self.nodes.len();
        self.nodes.push(String::new());
        self.index.insert(value, index);
        let mut node = String::new();
        let fact = (self.facts)(value);
        if let Some(constant) = func.value_u256(value) {
            let _ = write!(node, "{{\"o\":\"const\",\"w\":{width},\"c\":\"{constant:#x}\"}}");
            self.nodes[index] = node;
            return index;
        }
        let interior = match self.depths.get(&value) {
            Some(&depth) if depth > 0 && self.nodes.len() < MAX_NODES => self.interior(value),
            _ => None,
        };
        // The facts the analysis has for a value it does not expand.
        let leaf_fact = || {
            let facts = int_facts_with(func, value, 0, &mut 0, &|_| None);
            (facts.lo, facts.hi)
        };
        match interior {
            Some((name, operands, extra)) => {
                let back_edges = self.back_edges(value);
                let operands = operands
                    .into_iter()
                    .enumerate()
                    .map(|(position, operand)| {
                        // A cycle through a phi, or a value a back edge carries from the previous
                        // iteration, leaves an unknown leaf.
                        match self.index.get(&operand) {
                            _ if back_edges.get(position).copied().unwrap_or(false) => {
                                self.leaf(operand)
                            }
                            Some(&i) if self.nodes[i].is_empty() => self.leaf(operand),
                            _ => self.visit(operand),
                        }
                    })
                    .collect::<Vec<_>>();
                let _ = write!(node, "{{\"o\":\"{name}\",\"w\":{width},\"a\":{operands:?}{extra}");
                if let Some((lo, hi)) = fact {
                    let _ = write!(node, ",\"lo\":\"{lo:#x}\",\"hi\":\"{hi:#x}\"");
                }
                node.push('}');
            }
            None => {
                let (lo, hi) = fact.unwrap_or_else(leaf_fact);
                let source = match func.value(value) {
                    Value::Arg(index) => format!("arg{}", index.index()),
                    Value::Inst(inst) => func.inst(*inst).kind.op_def().mnemonic.to_string(),
                    _ => "other".into(),
                };
                let _ = write!(
                    node,
                    "{{\"o\":\"leaf\",\"w\":{width},\"s\":\"{source}\",\"lo\":\"{lo:#x}\",\"hi\":\"{hi:#x}\"}}"
                );
            }
        }
        self.nodes[index] = node;
        index
    }

    /// For a phi, whether each incoming value arrives over a back edge, from a block the phi's
    /// block dominates; empty for other values.
    fn back_edges(&mut self, value: ValueId) -> Vec<bool> {
        let func = self.func;
        let (Value::Inst(inst), Some(InstKind::Phi(incoming))) =
            (func.value(value), func.value_inst_kind(value))
        else {
            return Vec::new();
        };
        let (cfg, blocks) =
            self.dominance.get_or_insert_with(|| (CfgInfo::new(func), func.inst_block_table()));
        let Some(header) = blocks[*inst] else { return vec![false; incoming.len()] };
        incoming.iter().map(|&(pred, _)| cfg.dominators().dominates(header, pred)).collect()
    }

    /// An unknown leaf for the previous iteration's value of a value already on the slicing
    /// path, shared by all its uses.
    fn leaf(&mut self, value: ValueId) -> usize {
        if let Some(&index) = self.cycles.get(&value) {
            return index;
        }
        let width = integer_bits(self.func, value).min(256);
        self.nodes.push(format!(
            "{{\"o\":\"leaf\",\"w\":{width},\"s\":\"cycle\",\"lo\":\"0x0\",\"hi\":\"{:#x}\"}}",
            integer_mask(width)
        ));
        self.cycles.insert(value, self.nodes.len() - 1);
        self.nodes.len() - 1
    }
}
