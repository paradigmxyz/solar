//! Symbolic words and the paths through one block of the final EVM IR, as the loop's bound reads
//! them: a word is a literal, a header stack word, an operation on words, a calldata or storage
//! read, the call value or the calldata size.
//!
//! Every word nests at most [`MAX_DEPTH`] levels and spans at most [`MAX_NODES`] nodes, counted
//! as a tree: a block that would build a larger one is refused. So the recursion over a word
//! ([`evaluate`], [`render`], comparing, hashing and dropping it) stays within a thread's stack and
//! its node budget, whatever the stage document holds.

use crate::{MAX_DEPTH, MAX_NODES, fuel::Unsupported, program::I};
use alloy_primitives::U256;
use std::{
    collections::{BTreeMap, VecDeque},
    hash::{Hash, Hasher},
    ops::Deref,
    rc::Rc,
};

/// A symbolic word, shared, with its nesting depth and its size as a tree.
#[derive(Clone, Debug)]
pub struct W(Rc<Node>);

#[derive(Debug)]
struct Node {
    word: Word,
    depth: usize,
    size: usize,
}

impl W {
    /// The word, or a refusal when it nests deeper than [`MAX_DEPTH`] or spans more than
    /// [`MAX_NODES`] nodes.
    pub fn new(word: Word) -> Result<Self, Unsupported> {
        let children: &[Self] = match &word {
            Word::Op(_, args) => args,
            Word::Cdw(a) | Word::Sload(_, a) => std::slice::from_ref(a),
            Word::Lit(_) | Word::Var(_) | Word::Cv | Word::Cds => &[],
        };
        let depth = 1 + children.iter().map(|c| c.0.depth).max().unwrap_or_default();
        let size = children.iter().fold(1usize, |n, c| n.saturating_add(c.0.size));
        if depth > MAX_DEPTH {
            return Err(Unsupported(format!(
                "a symbolic word nests deeper than {MAX_DEPTH} operations"
            )));
        }
        if size > MAX_NODES {
            return Err(Unsupported(format!("a symbolic word has more than {MAX_NODES} nodes")));
        }
        Ok(Self(Rc::new(Node { word, depth, size })))
    }

    /// A word without operands.
    fn leaf(word: Word) -> Self {
        Self(Rc::new(Node { word, depth: 1, size: 1 }))
    }
}

impl Deref for W {
    type Target = Word;

    fn deref(&self) -> &Word {
        &self.0.word
    }
}

impl PartialEq for W {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
            || (self.0.size == other.0.size && self.0.word == other.0.word)
    }
}

impl Eq for W {}

impl Hash for W {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.word.hash(state);
    }
}

/// The state a storage read sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// The call's initial state: the entry's first block reads it.
    Initial,
    /// The state some later block is entered with.
    At(usize),
}

/// A symbolic word.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Word {
    /// A literal.
    Lit(U256),
    /// The header stack's word at this depth (`w<k>`).
    Var(usize),
    /// An operation on words, the top of the stack first.
    Op(&'static str, Vec<W>),
    /// The calldata word at an offset.
    Cdw(W),
    /// The storage word at a slot of a state.
    Sload(State, W),
    /// The call value.
    Cv,
    /// The calldata size.
    Cds,
}

pub(crate) fn lit(n: U256) -> W {
    W::leaf(Word::Lit(n))
}

pub(crate) fn header_word(k: usize) -> W {
    W::leaf(Word::Var(k))
}

pub(crate) fn op(name: &'static str, args: Vec<W>) -> Result<W, Unsupported> {
    W::new(Word::Op(name, args))
}

/// A symbolic stack, its top first.
pub type Stack = VecDeque<W>;

const BIN: &[&str] =
    &["add", "sub", "mul", "div", "lt", "gt", "eq", "and", "or", "xor", "shl", "shr", "byte"];
const UN: &[&str] = &["iszero", "not"];

/// What the call is known to be: its value, calldata size and selector, when known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// The call value.
    pub cv: Option<U256>,
    /// The calldata size.
    pub cds: Option<U256>,
    /// The selector.
    pub sel: Option<U256>,
}

impl Facts {
    /// A call of `selector` with `nargs` word arguments and no value.
    pub fn call(selector: u32, nargs: u32) -> Self {
        Self {
            cv: Some(U256::ZERO),
            cds: Some(U256::from(4 + 32 * u64::from(nargs))),
            sel: Some(U256::from(selector)),
        }
    }
}

fn is_selector(args: &[W]) -> bool {
    matches!(args, [a, b] if **a == Word::Lit(U256::from(224))
        && matches!(&**b, Word::Cdw(o) if **o == Word::Lit(U256::ZERO)))
}

/// The value of a word under the call's facts, if they fix it.
pub fn evaluate(e: &Word, facts: &Facts) -> Option<U256> {
    match e {
        Word::Lit(n) => Some(*n),
        Word::Cv => facts.cv,
        Word::Cds => facts.cds,
        Word::Op("shr", args) if is_selector(args) => facts.sel,
        Word::Op(name, args) => {
            let vs = args.iter().map(|a| evaluate(a, facts)).collect::<Option<Vec<_>>>()?;
            let a = vs[0];
            let b = vs.get(1).copied().unwrap_or_default();
            let bit = |x: bool| U256::from(x as u8);
            Some(match *name {
                "add" => a.wrapping_add(b),
                "sub" => a.wrapping_sub(b),
                "mul" => a.wrapping_mul(b),
                "div" => a.checked_div(b).unwrap_or_default(),
                "lt" => bit(a < b),
                "gt" => bit(a > b),
                "eq" => bit(a == b),
                "and" => a & b,
                "or" => a | b,
                "xor" => a ^ b,
                "shl" if a < U256::from(256) => b << a.to::<usize>(),
                "shr" if a < U256::from(256) => b >> a.to::<usize>(),
                "shl" | "shr" => U256::ZERO,
                "iszero" => bit(a.is_zero()),
                "not" => !a,
                _ => return None,
            })
        }
        Word::Var(_) | Word::Cdw(_) | Word::Sload(..) => None,
    }
}

/// The word as the Lean proof would write it, for messages.
pub fn render(e: &Word) -> String {
    let arg = |a: &Word| match a {
        Word::Lit(_) | Word::Var(_) => render(a),
        _ => format!("({})", render(a)),
    };
    match e {
        Word::Lit(n) if *n >= U256::from(1u32 << 16) => format!("0x{n:x}"),
        Word::Lit(n) => n.to_string(),
        Word::Var(k) => format!("w{k}"),
        Word::Op(name, args) => {
            let args: Vec<_> = args.iter().map(|a| arg(a)).collect();
            format!("EvmRules.Evm.{name} {}", args.join(" "))
        }
        Word::Cdw(a) => format!("calldataWord call {}", arg(a)),
        Word::Sload(s, a) => {
            let s = match s {
                State::Initial => "(State.initial call)".to_string(),
                State::At(n) => format!("s{n}"),
            };
            format!("{s}.storage {}", arg(a))
        }
        Word::Cv => "BitVec.ofNat 256 call.callvalue".to_string(),
        Word::Cds => "BitVec.ofNat 256 call.calldata.size".to_string(),
    }
}

/// A conditional jump on a path: its word, whether it is taken, and whether the facts decide it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jumpi {
    /// The word it tests.
    pub word: W,
    /// Whether the jump is taken.
    pub taken: bool,
    /// Whether the call's facts decide it.
    pub decided: bool,
}

/// Where a path through a block ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// A stop, return or revert.
    Halt,
    /// A jump to a block, with the stack it is entered with.
    Goto(usize, Stack),
}

/// One path through a block: its free decisions, its conditional jumps and its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Whether each undecided jump is taken, in order.
    pub choices: Vec<bool>,
    /// Every conditional jump on the path.
    pub jumpis: Vec<Jumpi>,
    /// Where it ends.
    pub end: End,
}

fn short(i: &I) -> Unsupported {
    Unsupported(format!("the stack is too short for instruction {}", i.py_repr()))
}

/// The block on one path: `choices` says, for each undecided jumpi in order, whether it is
/// taken. `None` when the path needs one more choice. A storage read sees the block's own
/// earlier writes: a literal slot it wrote reads the word written, another literal slot reads the
/// entry state; a read the writes could alias is refused. A write at a computed slot may
/// overwrite any slot, so it forgets every literal slot written before it.
fn run_path(
    instrs: &[I],
    stack: &Stack,
    state: State,
    facts: &Facts,
    choices: &[bool],
) -> Result<(Vec<Jumpi>, Option<End>), Unsupported> {
    let mut st = stack.clone();
    let (mut js, mut ci) = (Vec::new(), 0);
    let (mut stored, mut computed) = (BTreeMap::<U256, W>::new(), false);
    for i in instrs {
        let pop = |st: &mut Stack| st.pop_front().ok_or_else(|| short(i));
        match i {
            I::Push(v) => st.push_front(lit(*v)),
            I::Dup(k) => {
                let w = st.get(*k as usize).cloned().ok_or_else(|| short(i))?;
                st.push_front(w);
            }
            I::Swap(k) => {
                let j = *k as usize + 1;
                if j >= st.len() {
                    return Err(short(i));
                }
                st.swap(0, j);
            }
            I::Stack("pop") => {
                pop(&mut st)?;
            }
            I::Stack("calldatasize") => st.push_front(W::leaf(Word::Cds)),
            I::Stack(name) if BIN.contains(name) => {
                let (a, b) = (pop(&mut st)?, pop(&mut st)?);
                st.push_front(op(name, vec![a, b])?);
            }
            I::Stack(name) if UN.contains(name) => {
                let a = pop(&mut st)?;
                st.push_front(op(name, vec![a])?);
            }
            I::Stack(name) => return Err(Unsupported(format!("stack operation {name}"))),
            I::Effect("callvalue", _) => st.push_front(W::leaf(Word::Cv)),
            I::Effect("calldataload", _) => {
                let a = pop(&mut st)?;
                st.push_front(W::new(Word::Cdw(a))?);
            }
            I::Effect("sload", _) => {
                let key = pop(&mut st)?;
                let literal = if let Word::Lit(k) = *key { Some(k) } else { None };
                if let Some(w) = literal.and_then(|k| stored.get(&k)) {
                    st.push_front(w.clone());
                } else if computed || (literal.is_none() && !stored.is_empty()) {
                    return Err(Unsupported(
                        "a storage read after a write in the same block, at a slot the write may \
                         alias"
                            .to_string(),
                    ));
                } else {
                    st.push_front(W::new(Word::Sload(state, key))?);
                }
            }
            I::Effect("sstore", _) => {
                let (key, value) = (pop(&mut st)?, pop(&mut st)?);
                if let Word::Lit(k) = *key {
                    stored.insert(k, value);
                } else {
                    stored.clear();
                    computed = true;
                }
            }
            I::Store => {
                pop(&mut st)?;
                pop(&mut st)?;
            }
            I::Jump(t) => return Ok((js, Some(End::Goto(*t, st)))),
            I::Jumpi(t) => {
                let c = pop(&mut st)?;
                let (taken, decided) = match evaluate(&c, facts) {
                    Some(v) => (!v.is_zero(), true),
                    None => {
                        let Some(&taken) = choices.get(ci) else { return Ok((js, None)) };
                        ci += 1;
                        (taken, false)
                    }
                };
                js.push(Jumpi { word: c, taken, decided });
                if taken {
                    return Ok((js, Some(End::Goto(*t, st))));
                }
            }
            I::Stop | I::Ret | I::Revert => return Ok((js, Some(End::Halt))),
            _ => return Err(Unsupported(format!("instruction {}", i.py_repr()))),
        }
    }
    Err(Unsupported("a block falls through".to_string()))
}

/// Every path through a block, the paths with fewer choices first and a taken jump before the
/// one not taken.
pub(crate) fn outcomes(
    instrs: &[I],
    stack: &Stack,
    state: State,
    facts: &Facts,
) -> Result<Vec<Outcome>, Unsupported> {
    let (mut out, mut todo) = (Vec::new(), VecDeque::from([Vec::new()]));
    while let Some(choices) = todo.pop_front() {
        match run_path(instrs, stack, state, facts, &choices)? {
            (_, None) => {
                for t in [true, false] {
                    let mut ch = choices.clone();
                    ch.push(t);
                    todo.push_back(ch);
                }
            }
            (jumpis, Some(end)) => out.push(Outcome { choices, jumpis, end }),
        }
    }
    Ok(out)
}
