//! Untrusted loop invariant and measure inference over the leaves of a loop's cut-point check
//! ([`crate::leaves`]).
//!
//! The loop is encoded as constrained Horn clauses over the header valuation's words and z3's
//! Spacer is asked for an interpretation of the unknown invariant, which is translated into
//! `Verify.LoopSource.Equiv.Inv.F` formulas ([`engine`]); an interval abstract interpretation with
//! thresholds is the fallback. A decreasing measure is then searched for, and every obligation the
//! Lean side states (the sequents of `Verify.Phase3.Infer.allSeqsW`, hypotheses sliced the same
//! way, [`all_seqs`]) is screened with z3. The result is a
//! [`solar_certify_schema::invariant::LoopCandidate`].
//!
//! Nothing here is trusted: z3's answers only choose candidates, and only the kernel's checks
//! count.
//!
//! Words are naturals below 2^256 and every operation is `WExpr.eval`'s: add and sub modulo 2^256,
//! comparisons 0 or 1, `iszero`, `not`, `sel`.

pub mod annotation;
pub mod engine;
pub mod smt;
pub mod translate;

use crate::leaves::{Fact, Leaf, OByte, Out, Tree, Word};
use alloy_primitives::{Signed, U256};
use solar_certify_schema::invariant::{BinOp, F, UnOp};
use std::{collections::HashSet, fmt};

pub use engine::{Engine, Options, Outcome, Target, infer, mir_candidate, while_candidate};

/// A signed integer wide enough for the linear terms of a model over words.
pub type Z = Signed<512, 8>;

/// A word or formula outside what the encoder or the translator handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

/// `Inv.F`: a formula over words.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Fm {
    /// `e != 0` (`true`) or `e == 0` (`false`).
    Fact(Word, bool),
    Le(Word, Word),
    Lt(Word, Word),
    Eq(Word, Word),
    /// `a + d = b + c` as integers.
    Lin(Word, Word, Word, Word),
    Or(Box<Self>, Box<Self>),
    Not(Box<Self>),
}

/// `0 < 0`.
pub fn ffalse() -> Fm {
    Fm::Lt(Word::num(0), Word::num(0))
}

impl Fm {
    /// `F.or f g`.
    pub fn or(f: Self, g: Self) -> Self {
        Self::Or(Box::new(f), Box::new(g))
    }

    /// `F.not f`.
    pub fn negate(f: Self) -> Self {
        Self::Not(Box::new(f))
    }

    /// The schema's `F`.
    pub fn to_schema(&self) -> F {
        match self {
            Self::Fact(e, b) => F::Fact { e: e.to_schema(), b: *b },
            Self::Le(a, b) => F::Le { a: a.to_schema(), b: b.to_schema() },
            Self::Lt(a, b) => F::Lt { a: a.to_schema(), b: b.to_schema() },
            Self::Eq(a, b) => F::Eq { a: a.to_schema(), b: b.to_schema() },
            Self::Lin(a, b, c, d) => {
                F::Lin { a: a.to_schema(), b: b.to_schema(), c: c.to_schema(), d: d.to_schema() }
            }
            Self::Or(f, g) => F::Or { f: Box::new(f.to_schema()), g: Box::new(g.to_schema()) },
            Self::Not(f) => F::Not { f: Box::new(f.to_schema()) },
        }
    }

    /// The words it compares.
    pub fn words(&self) -> Vec<&Word> {
        match self {
            Self::Fact(e, _) => vec![e],
            Self::Le(a, b) | Self::Lt(a, b) | Self::Eq(a, b) => vec![a, b],
            Self::Lin(a, b, c, d) => vec![a, b, c, d],
            Self::Or(f, g) => {
                let mut v = f.words();
                v.extend(g.words());
                v
            }
            Self::Not(f) => f.words(),
        }
    }

    /// `Inv.leaves` of every word.
    pub fn leaves(&self) -> Vec<Word> {
        self.words().into_iter().flat_map(wleaves).collect()
    }

    /// `Inv.sub`: argument `n + k` replaced by header word `k`.
    pub fn sub(&self, n: u32, hs: &[Word]) -> Self {
        let s = |w: &Word| wsub(n, hs, w);
        match self {
            Self::Fact(e, b) => Self::Fact(s(e), *b),
            Self::Le(a, b) => Self::Le(s(a), s(b)),
            Self::Lt(a, b) => Self::Lt(s(a), s(b)),
            Self::Eq(a, b) => Self::Eq(s(a), s(b)),
            Self::Lin(a, b, c, d) => Self::Lin(s(a), s(b), s(c), s(d)),
            Self::Or(f, g) => Self::or(f.sub(n, hs), g.sub(n, hs)),
            Self::Not(f) => Self::negate(f.sub(n, hs)),
        }
    }

    /// `F.Holds` at a valuation of the argument words (storage, hashes and the caller read 0).
    pub fn holds(&self, args: &[U256]) -> Result<bool, Unsupported> {
        let ev = |e: &Word| weval(e, args);
        Ok(match self {
            Self::Fact(e, b) => (ev(e)?.is_zero()) == !*b,
            Self::Le(a, b) => ev(a)? <= ev(b)?,
            Self::Lt(a, b) => ev(a)? < ev(b)?,
            Self::Eq(a, b) => ev(a)? == ev(b)?,
            Self::Lin(a, b, c, d) => {
                ev(a)?.overflowing_add(ev(d)?) == ev(b)?.overflowing_add(ev(c)?)
            }
            Self::Or(f, g) => f.holds(args)? || g.holds(args)?,
            Self::Not(f) => !f.holds(args)?,
        })
    }
}

fn byte_of(n: U256, i: u32) -> u8 {
    if i < 32 { n.byte(31 - i as usize) } else { 0 }
}

/// `BinOp`'s evaluation.
pub fn bin_eval(op: BinOp, a: U256, b: U256) -> U256 {
    let small = |x: U256| if x < U256::from(256) { Some(x.to::<usize>()) } else { None };
    let bool_word = |c: bool| U256::from(c as u8);
    match op {
        BinOp::Add => a.wrapping_add(b),
        BinOp::Sub => a.wrapping_sub(b),
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::Div => a.checked_div(b).unwrap_or_default(),
        BinOp::Lt => bool_word(a < b),
        BinOp::Gt => bool_word(b < a),
        BinOp::Eq => bool_word(a == b),
        BinOp::And => a & b,
        BinOp::Or => a | b,
        BinOp::Xor => a ^ b,
        BinOp::Shl => small(a).map_or(U256::ZERO, |s| b << s),
        BinOp::Shr => small(a).map_or(U256::ZERO, |s| b >> s),
        BinOp::Byte => {
            if a < U256::from(32) {
                U256::from(byte_of(b, a.to::<u32>()))
            } else {
                U256::ZERO
            }
        }
    }
}

/// `UnOp`'s evaluation.
pub fn un_eval(op: UnOp, a: U256) -> U256 {
    match op {
        UnOp::Iszero => U256::from(a.is_zero() as u8),
        UnOp::Not => !a,
    }
}

/// `WExpr.eval` at a valuation with argument words `args` (past them: 0), empty storage and caller
/// 0. A hash is unsupported.
pub fn weval(e: &Word, args: &[U256]) -> Result<U256, Unsupported> {
    Ok(match e {
        Word::Lit { n } => *n,
        Word::Arg { i } => args.get(*i as usize).copied().unwrap_or_default(),
        Word::Init { .. } | Word::Sinit { .. } | Word::Caller => U256::ZERO,
        Word::Un { op, a } => un_eval(*op, weval(a, args)?),
        Word::Bin { op, a, b } => bin_eval(*op, weval(a, args)?, weval(b, args)?),
        Word::Sel { c, a, b } => {
            if weval(c, args)?.is_zero() {
                weval(b, args)?
            } else {
                weval(a, args)?
            }
        }
        Word::Hash { .. } => return Err(Unsupported("hash".into())),
    })
}

/// `WExpr.norm`: constant operations folded.
pub fn wnorm(e: &Word) -> Word {
    match e {
        Word::Un { op, a } => match wnorm(a) {
            Word::Lit { n } => Word::lit(un_eval(*op, n)),
            a => Word::un(*op, a),
        },
        Word::Bin { op, a, b } => match (wnorm(a), wnorm(b)) {
            (Word::Lit { n: x }, Word::Lit { n: y }) => Word::lit(bin_eval(*op, x, y)),
            (a, b) => Word::bin(*op, a, b),
        },
        Word::Sinit { k } => Word::Sinit { k: Box::new(wnorm(k)) },
        Word::Sel { c, a, b } => {
            let (c, a, b) = (wnorm(c), wnorm(a), wnorm(b));
            match c {
                Word::Lit { n } => {
                    if n.is_zero() {
                        b
                    } else {
                        a
                    }
                }
                c => Word::Sel { c: Box::new(c), a: Box::new(a), b: Box::new(b) },
            }
        }
        Word::Hash { a, b } => Word::Hash { a: Box::new(wnorm(a)), b: Box::new(wnorm(b)) },
        e => e.clone(),
    }
}

/// `OByte.norm`.
pub fn bnorm(b: &OByte) -> OByte {
    match b {
        OByte::Lit { b } => OByte::Lit { b: *b },
        OByte::ByteOf { e, i } => match wnorm(e) {
            Word::Lit { n } => OByte::Lit { b: byte_of(n, *i) },
            en => OByte::ByteOf { e: en, i: *i },
        },
    }
}

/// `Inv.sub` on a word.
pub fn wsub(n: u32, hs: &[Word], e: &Word) -> Word {
    let s = |w: &Word| Box::new(wsub(n, hs, w));
    match e {
        Word::Arg { i } if *i >= n => hs.get((i - n) as usize).cloned().unwrap_or(Word::num(0)),
        Word::Un { op, a } => Word::Un { op: *op, a: s(a) },
        Word::Bin { op, a, b } => Word::Bin { op: *op, a: s(a), b: s(b) },
        Word::Sinit { k } => Word::Sinit { k: s(k) },
        Word::Sel { c, a, b } => Word::Sel { c: s(c), a: s(a), b: s(b) },
        Word::Hash { a, b } => Word::Hash { a: s(a), b: s(b) },
        e => e.clone(),
    }
}

/// `Inv.leaves`: the argument and storage words a word reads.
pub fn wleaves(e: &Word) -> Vec<Word> {
    match e {
        Word::Lit { .. } => vec![],
        Word::Arg { .. } | Word::Init { .. } | Word::Caller => vec![e.clone()],
        Word::Un { a, .. } => wleaves(a),
        Word::Bin { a, b, .. } => [wleaves(a), wleaves(b)].concat(),
        Word::Sinit { k } => [vec![e.clone()], wleaves(k)].concat(),
        Word::Sel { c, a, b } => [wleaves(c), wleaves(a), wleaves(b)].concat(),
        Word::Hash { a, b } => [vec![e.clone()], wleaves(a), wleaves(b)].concat(),
    }
}

/// The distinct items, first occurrence first.
pub fn dedup<T: Clone + Eq + std::hash::Hash>(xs: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    xs.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// Facts as formulas.
pub fn facts_f(k: &[Fact]) -> Vec<Fm> {
    k.iter().map(|f| Fm::Fact(f.e.clone(), f.b)).collect()
}

fn path_f(p: &[(Word, bool)]) -> Vec<Fm> {
    p.iter().map(|(e, b)| Fm::Fact(e.clone(), *b)).collect()
}

/// No fact of the case holds... as `¬f₁ ∨ ¬f₂ ∨ … ∨ False`.
pub fn no_case(c: &[Fact]) -> Fm {
    let mut g = ffalse();
    for f in c.iter().rev() {
        g = Fm::or(Fm::negate(Fm::Fact(f.e.clone(), f.b)), g);
    }
    g
}

// Slicing, exactly as `Inv.slice` and `Seq.hyp` (the Lean sequents keep only these hypotheses).

fn slice_step(hyps: &[Fm], ls: &[Word]) -> Vec<Word> {
    let keys: HashSet<&Word> = ls.iter().collect();
    let more = hyps.iter().filter_map(|h| {
        let hl = h.leaves();
        hl.iter().any(|y| keys.contains(y)).then_some(hl)
    });
    let more: Vec<Word> = more.flatten().collect();
    dedup(ls.iter().cloned().chain(more))
}

fn slice_leaves(hyps: &[Fm], mut k: u32, mut ls: Vec<Word>) -> Vec<Word> {
    while k > 0 {
        let ls2 = slice_step(hyps, &ls);
        if ls2.len() == ls.len() {
            return ls;
        }
        ls = ls2;
        k -= 1;
    }
    ls
}

/// `Inv.slice k hyps seed`.
pub fn slice(k: u32, hyps: &[Fm], seed: &[Fm]) -> Vec<Fm> {
    let ls = slice_leaves(hyps, k, dedup(seed.iter().flat_map(Fm::leaves)));
    let keys: HashSet<&Word> = ls.iter().collect();
    hyps.iter().filter(|h| h.leaves().iter().all(|y| keys.contains(y))).cloned().collect()
}

/// `Seq.hyp`: the hypotheses of `S` the goal and facts reach, then the facts.
pub fn hyp(s: &[Fm], k: &[Fm], g: Option<&Fm>) -> Vec<Fm> {
    let seed: Vec<Fm> = g.into_iter().cloned().chain(k.iter().cloned()).collect();
    let mut out = slice(1, s, &seed);
    out.extend(k.iter().cloned());
    out
}

/// One halt of a tree, borrowed.
#[derive(Clone, Copy, Debug)]
pub struct Halt<'a> {
    /// Whether the call succeeds.
    pub ok: bool,
    /// The output bytes.
    pub out: &'a [OByte],
    /// The storage writes.
    pub writes: &'a [(Word, Word)],
    /// The number of logs.
    pub logs: usize,
}

/// The paths of a tree to its halts, each with the conditions it takes.
pub fn paths(t: &Tree) -> Vec<(Vec<(Word, bool)>, Halt<'_>)> {
    match t {
        Tree::Halt { ok, out, writes, logs } => {
            vec![(vec![], Halt { ok: *ok, out, writes, logs: *logs })]
        }
        Tree::Ite { c, t, e } => {
            let mut v: Vec<_> = paths(t)
                .into_iter()
                .map(|(mut p, h)| {
                    p.insert(0, (c.clone(), true));
                    (p, h)
                })
                .collect();
            v.extend(paths(e).into_iter().map(|(mut p, h)| {
                p.insert(0, (c.clone(), false));
                (p, h)
            }));
            v
        }
    }
}

fn read_lit(k: U256, ws: &[(Word, Word)]) -> Option<Word> {
    for (key, e) in ws {
        let Word::Lit { n } = key else { return None };
        if *n == k {
            return Some(e.clone());
        }
    }
    Some(Word::Init { slot: k })
}

fn lit_keys(ws: &[(Word, Word)]) -> bool {
    ws.iter().all(|(k, _)| matches!(k, Word::Lit { .. }))
}

/// `Inv.haltGoals`: `None` outside its procedure.
pub fn halt_goals(h: Halt<'_>, h2: Halt<'_>) -> Option<Vec<Fm>> {
    if h.ok != h2.ok {
        return Some(vec![ffalse()]);
    }
    let no: Vec<OByte> = h.out.iter().map(bnorm).collect();
    let no2: Vec<OByte> = h2.out.iter().map(bnorm).collect();
    if no == no2
        && no.iter().all(|b| matches!(b, OByte::Lit { .. }))
        && h.logs == 0
        && h2.logs == 0
        && lit_keys(h.writes)
        && lit_keys(h2.writes)
    {
        if !h.ok {
            return Some(vec![]);
        }
        let keys = h.writes.iter().chain(h2.writes).map(|(k, _)| match k {
            Word::Lit { n } => *n,
            _ => unreachable!(),
        });
        return Some(
            keys.map(|k| Fm::Eq(read_lit(k, h.writes).unwrap(), read_lit(k, h2.writes).unwrap()))
                .collect(),
        );
    }
    None
}

fn byte_goal(a: &OByte, b: &OByte) -> Option<Vec<Fm>> {
    if bnorm(a) == bnorm(b) {
        return Some(vec![]);
    }
    match (a, b) {
        (OByte::ByteOf { e: x, i }, OByte::ByteOf { e: y, i: j }) if i == j => {
            Some(vec![Fm::Eq(x.clone(), y.clone())])
        }
        _ => None,
    }
}

/// `Verify.Phase3.Infer.haltGoalsW`.
pub fn halt_goals_w(h: Halt<'_>, h2: Halt<'_>) -> Option<Vec<Fm>> {
    if let Some(gs) = halt_goals(h, h2) {
        return Some(gs);
    }
    if h.ok == h2.ok && h.writes == h2.writes && h.logs == h2.logs && h.out.len() == h2.out.len() {
        let mut gs = vec![];
        for (a, b) in h.out.iter().zip(h2.out) {
            gs.extend(byte_goal(a, b)?);
        }
        return Some(gs);
    }
    None
}

/// One sequent: hypotheses, the goal (none: the hypotheses are contradictory), and its task kind
/// (for diagnostics).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seq {
    /// The hypotheses.
    pub hyps: Vec<Fm>,
    /// The goal.
    pub goal: Option<Fm>,
    /// The task kind.
    pub kind: String,
    /// The conjunct of the invariant an initiation or preservation sequent is about.
    pub conjunct: Option<usize>,
}

fn seq(hyps: Vec<Fm>, goal: Option<Fm>, kind: String) -> Seq {
    Seq { hyps, goal, kind, conjunct: None }
}

fn end_seqs(s: &[Fm], k: &[Fm], t2: &Tree, t: &Tree, kind: &str, out: &mut Vec<Seq>) {
    for (p2, h2) in paths(t2) {
        for (p, h) in paths(t) {
            let mut kk = k.to_vec();
            kk.extend(path_f(&p2));
            kk.extend(path_f(&p));
            match halt_goals_w(h2, h) {
                Some(gs) => {
                    for g in gs {
                        out.push(seq(hyp(s, &kk, Some(&g)), Some(g), kind.into()));
                    }
                }
                None => out.push(seq(
                    hyp(s, &kk, None),
                    None,
                    format!("{kind} (ends not comparable: must be unreachable)"),
                )),
            }
        }
    }
}

fn below(n: u32, w: &Word) -> bool {
    wleaves(w).iter().all(|l| !matches!(l, Word::Arg { i } if *i >= n))
}

/// Whether the tree reads only the call's words (no header word).
pub fn tree_below(n: u32, t: &Tree) -> bool {
    match t {
        Tree::Ite { c, t, e } => below(n, c) && tree_below(n, t) && tree_below(n, e),
        Tree::Halt { out, writes, .. } => {
            out.iter().all(|b| match b {
                OByte::ByteOf { e, .. } => below(n, e),
                OByte::Lit { .. } => true,
            }) && writes.iter().all(|(k, v)| below(n, k) && below(n, v))
        }
    }
}

/// The sequents of `allSeqsW`, each tagged with its task kind.
pub fn all_seqs(
    n: u32,
    cases: &[Vec<Fact>],
    t: &Tree,
    le: &[Leaf],
    li: &[Leaf],
    inv: &[Fm],
    mu: &Word,
) -> Vec<Seq> {
    let mut out = vec![];
    if !tree_below(n, t) {
        out.push(seq(
            vec![],
            Some(ffalse()),
            "below: the property's tree reads a header word".into(),
        ));
    }
    for (fi, f) in inv.iter().enumerate() {
        for (j, l) in le.iter().enumerate() {
            if let Out::Back { words } = &l.out {
                let g = f.sub(n, words);
                out.push(Seq {
                    hyps: hyp(&[], &facts_f(&l.facts), Some(&g)),
                    goal: Some(g),
                    kind: format!("initiation: I[{fi}] after entry arrival le[{j}]"),
                    conjunct: Some(fi),
                });
            }
        }
        for (j, l) in li.iter().enumerate() {
            if let Out::Back { words } = &l.out {
                let g = f.sub(n, words);
                out.push(Seq {
                    hyps: hyp(inv, &facts_f(&l.facts), Some(&g)),
                    goal: Some(g),
                    kind: format!("preservation: I[{fi}] after iteration back edge li[{j}]"),
                    conjunct: Some(fi),
                });
            }
        }
    }
    for (j, l) in le.iter().enumerate() {
        if let Out::Exit { tree } = &l.out {
            let kind = format!("sufficiency: entry end le[{j}] is the property");
            end_seqs(&[], &facts_f(&l.facts), tree, t, &kind, &mut out);
        }
    }
    for (j, l) in li.iter().enumerate() {
        match &l.out {
            Out::Exit { tree } => {
                let kind = format!("sufficiency: iteration exit li[{j}] is the property");
                end_seqs(inv, &facts_f(&l.facts), tree, t, &kind, &mut out);
            }
            Out::Back { words } => {
                let g = Fm::Lt(wsub(n, words, mu), mu.clone());
                out.push(seq(
                    hyp(inv, &facts_f(&l.facts), Some(&g)),
                    Some(g),
                    format!("decrease: the measure falls on back edge li[{j}]"),
                ));
            }
        }
    }
    let cover: Vec<Fm> = cases.iter().map(|c| no_case(c)).collect();
    out.push(seq(hyp(inv, &cover, None), None, "cover: some case holds under I".into()));
    out
}

// Printing.

/// A word in mathematical notation.
pub fn fmt_w(e: &Word) -> String {
    match e {
        Word::Lit { n } => n.to_string(),
        Word::Arg { i } => format!("x{i}"),
        Word::Init { slot } => format!("s[{slot}]"),
        Word::Un { op, a } => format!("{}({})", crate::leaves::un_name(*op), fmt_w(a)),
        Word::Bin { op, a, b } => {
            let sym = match op {
                BinOp::Add => Some("+"),
                BinOp::Sub => Some("-"),
                BinOp::Lt => Some("<"),
                BinOp::Gt => Some(">"),
                BinOp::Eq => Some("=="),
                _ => None,
            };
            match sym {
                Some(s) => format!("({} {s} {})", fmt_w(a), fmt_w(b)),
                None => format!("{}({}, {})", crate::leaves::bin_name(*op), fmt_w(a), fmt_w(b)),
            }
        }
        e => e.legacy(),
    }
}

/// A formula in mathematical notation.
pub fn fmt_f(f: &Fm) -> String {
    match f {
        Fm::Fact(e, b) => format!("{} {} 0", fmt_w(e), if *b { "!=" } else { "==" }),
        Fm::Le(a, b) => format!("{} <= {}", fmt_w(a), fmt_w(b)),
        Fm::Lt(a, b) => format!("{} < {}", fmt_w(a), fmt_w(b)),
        Fm::Eq(a, b) => format!("{} = {}", fmt_w(a), fmt_w(b)),
        Fm::Lin(a, b, c, d) => {
            format!("{} + {} = {} + {}", fmt_w(a), fmt_w(d), fmt_w(b), fmt_w(c))
        }
        Fm::Or(f, g) => format!("({} or {})", fmt_f(f), fmt_f(g)),
        Fm::Not(f) => format!("not ({})", fmt_f(f)),
    }
}

/// A word as a Lean term (for the generators that still read Lean text).
pub fn lean_w(e: &Word) -> Result<String, Unsupported> {
    Ok(match e {
        Word::Lit { n } => format!("(WExpr.lit {n})"),
        Word::Arg { i } => format!("(WExpr.arg {i})"),
        Word::Init { slot } => format!("(WExpr.init {slot})"),
        Word::Un { op, a } => {
            format!("(WExpr.un UnOp.{} {})", crate::leaves::un_name(*op), lean_w(a)?)
        }
        Word::Bin { op, a, b } => format!(
            "(WExpr.bin BinOp.{} {} {})",
            crate::leaves::bin_name(*op),
            lean_w(a)?,
            lean_w(b)?
        ),
        Word::Sel { c, a, b } => {
            format!("(WExpr.sel {} {} {})", lean_w(c)?, lean_w(a)?, lean_w(b)?)
        }
        Word::Sinit { .. } => return Err(Unsupported("sinit".into())),
        Word::Hash { .. } => return Err(Unsupported("hash".into())),
        Word::Caller => return Err(Unsupported("caller".into())),
    })
}

/// A formula as a Lean term.
pub fn lean_f(f: &Fm) -> Result<String, Unsupported> {
    Ok(match f {
        Fm::Fact(e, b) => format!("(F.fact {} {b})", lean_w(e)?),
        Fm::Le(a, b) => format!("(F.le {} {})", lean_w(a)?, lean_w(b)?),
        Fm::Lt(a, b) => format!("(F.lt {} {})", lean_w(a)?, lean_w(b)?),
        Fm::Eq(a, b) => format!("(F.eq {} {})", lean_w(a)?, lean_w(b)?),
        Fm::Lin(a, b, c, d) => {
            format!("(F.lin {} {} {} {})", lean_w(a)?, lean_w(b)?, lean_w(c)?, lean_w(d)?)
        }
        Fm::Or(f, g) => format!("(F.or {} {})", lean_f(f)?, lean_f(g)?),
        Fm::Not(f) => format!("(F.not {})", lean_f(f)?),
    })
}

/// A formula in the positional JSON of the leaves (`["lin", a, b, c, d]`), for reports.
pub fn legacy_f(f: &Fm) -> String {
    match f {
        Fm::Fact(e, b) => format!("[\"fact\", {}, {b}]", e.legacy()),
        Fm::Le(a, b) => format!("[\"le\", {}, {}]", a.legacy(), b.legacy()),
        Fm::Lt(a, b) => format!("[\"lt\", {}, {}]", a.legacy(), b.legacy()),
        Fm::Eq(a, b) => format!("[\"eq\", {}, {}]", a.legacy(), b.legacy()),
        Fm::Lin(a, b, c, d) => {
            format!("[\"lin\", {}, {}, {}, {}]", a.legacy(), b.legacy(), c.legacy(), d.legacy())
        }
        Fm::Or(f, g) => format!("[\"or\", {}, {}]", legacy_f(f), legacy_f(g)),
        Fm::Not(f) => format!("[\"not\", {}]", legacy_f(f)),
    }
}

/// A positional formula (`["le", a, b]`), as candidates are written today.
pub fn parse_legacy_f(j: &crate::leaves::json::J) -> Result<Fm, crate::leaves::LeavesError> {
    use crate::leaves::{LeavesError, json::J, word};
    let J::Arr(xs) = j else { return Err(LeavesError("expected a formula".into())) };
    let Some(J::Str(t)) = xs.first() else { return Err(LeavesError("expected a formula".into())) };
    let w = |i: usize| xs.get(i).ok_or_else(|| LeavesError(format!("bad {t}"))).and_then(word);
    let f = |i: usize| {
        xs.get(i).ok_or_else(|| LeavesError(format!("bad {t}"))).and_then(parse_legacy_f)
    };
    Ok(match t.as_str() {
        "fact" => Fm::Fact(w(1)?, matches!(xs.get(2), Some(J::Bool(true)))),
        "le" => Fm::Le(w(1)?, w(2)?),
        "lt" => Fm::Lt(w(1)?, w(2)?),
        "eq" => Fm::Eq(w(1)?, w(2)?),
        "lin" => Fm::Lin(w(1)?, w(2)?, w(3)?, w(4)?),
        "or" => Fm::or(f(1)?, f(2)?),
        "not" => Fm::negate(f(1)?),
        _ => return Err(LeavesError(format!("unknown formula {t}"))),
    })
}
