//! The engines (Spacer on Horn clauses, interval bounds with Houdini), the measure search, the
//! screening of every sequent and the report.

use super::{
    Fm, Seq, Unsupported, Z, all_seqs, annotation, dedup, facts_f, fmt_f, fmt_w, halt_goals_w,
    lean_f, lean_w, paths,
    smt::{self, SeqStatus, Z3},
    translate::{self, Model},
    weval, wleaves,
};
use crate::leaves::{Fact, Leaf, LoopLeaves, OByte, Out, Tree, Word, json::J};
use alloy_primitives::U256;
use serde::Serialize;
use serde_json::{Map, Value, json};
use solar_certify_schema::invariant::{BinOp, CandidateSource, Invariant, LoopCandidate};
use std::collections::{BTreeMap, BTreeSet};

/// The words a leaf reads: a back edge's header words; an exit's path facts, output-byte words and
/// storage writes (keys and values), which `halt_goals_w` compares with the property's.
pub fn leaf_words(o: &Out) -> Vec<Word> {
    match o {
        Out::Back { words } => words.clone(),
        Out::Exit { tree } => paths(tree)
            .into_iter()
            .flat_map(|(p, h)| {
                let mut v: Vec<Word> = p.into_iter().map(|(e, _)| e).collect();
                v.extend(h.out.iter().filter_map(|b| match b {
                    OByte::ByteOf { e, .. } => Some(e.clone()),
                    OByte::Lit { .. } => None,
                }));
                v.extend(h.writes.iter().flat_map(|(k, v)| [k.clone(), v.clone()]));
                v
            })
            .collect(),
    }
}

/// The header words some leaf reads, closed under the back edges' words that feed them.
pub fn live_header(leaves: &[&Leaf], n: u32, nhw: u32) -> Vec<u32> {
    let header = |w: &Word| -> Vec<u32> {
        wleaves(w)
            .into_iter()
            .filter_map(|l| match l {
                Word::Arg { i } if i >= n => Some(i - n),
                _ => None,
            })
            .collect()
    };
    let mut read: BTreeSet<u32> = BTreeSet::new();
    for l in leaves {
        let mut ws: Vec<Word> = l.facts.iter().map(|f| f.e.clone()).collect();
        if matches!(l.out, Out::Exit { .. }) {
            ws.extend(leaf_words(&l.out));
        }
        read.extend(ws.iter().flat_map(header));
    }
    loop {
        let mut more = read.clone();
        for l in leaves {
            if let Out::Back { words } = &l.out {
                for &k in &read {
                    if let Some(w) = words.get(k as usize) {
                        more.extend(header(w));
                    }
                }
            }
        }
        if more == read {
            return read.into_iter().filter(|&k| k < nhw).collect();
        }
        read = more;
    }
}

/// The Horn clauses, and what `Inv`'s parameters are.
#[derive(Clone, Debug)]
pub struct Chc {
    /// The SMT-LIB text.
    pub text: String,
    /// `Inv`'s parameters.
    pub params: Vec<String>,
    /// The storage slots read.
    pub slots: Vec<U256>,
    /// The live header words.
    pub live: Vec<u32>,
}

fn rng(vs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vs.iter().map(|v| format!("(<= 0 {v})")).collect();
    out.extend(vs.iter().map(|v| format!("(< {v} {})", smt::W)));
    out
}

fn clause(vs: &[String], body: &[String], head: &str) -> String {
    let q = vs.iter().map(|v| format!("({v} Int)")).collect::<Vec<_>>().join(" ");
    let b = if body.is_empty() { "true".to_string() } else { format!("(and {})", body.join(" ")) };
    format!("(assert (forall ({q}) (=> {b} {head})))")
}

fn query(
    vs: &[String],
    body: &[String],
    t2: &Tree,
    t: &Tree,
    env: &dyn Fn(&Word) -> String,
    out: &mut Vec<String>,
) -> Result<(), Unsupported> {
    for (p2, h2) in paths(t2) {
        for (p, h) in paths(t) {
            let mut b = body.to_vec();
            for (e, v) in p2.iter().chain(&p) {
                b.push(smt::smt_f(&Fm::Fact(e.clone(), *v), env)?);
            }
            match halt_goals_w(h2, h) {
                None => out.push(clause(vs, &b, "false")),
                Some(gs) if !gs.is_empty() => {
                    let gs =
                        gs.iter().map(|g| smt::smt_f(g, env)).collect::<Result<Vec<_>, _>>()?;
                    b.push(format!("(not (and {}))", dedup(gs).join(" ")));
                    out.push(clause(vs, &b, "false"));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// The CHC system over `Inv(x_0..x_{n-1}, h_live.., s_k..)`: init from the entry run's arrivals,
/// preservation from each iteration back edge under its facts, one query per end and path of `T`
/// (the end is the property, or the path is unreachable).
pub fn chc(le: &[Leaf], li: &[Leaf], n: u32, nhw: u32, t: &Tree) -> Result<Chc, Unsupported> {
    let all: Vec<&Leaf> = le.iter().chain(li).collect();
    let mut slots: BTreeSet<U256> = BTreeSet::new();
    for l in &all {
        let ws = leaf_words(&l.out).into_iter().chain(l.facts.iter().map(|f| f.e.clone()));
        for w in ws {
            for x in wleaves(&w) {
                if let Word::Init { slot } = x {
                    slots.insert(slot);
                }
            }
        }
    }
    let slots: Vec<U256> = slots.into_iter().collect();
    let xs: Vec<String> = (0..n).map(|i| format!("x{i}")).collect();
    let hs: Vec<String> = (0..nhw).map(|k| format!("h{k}")).collect();
    let ss: Vec<String> = slots.iter().map(|k| format!("s{k}")).collect();
    // NOTE: header words no leaf reads cannot matter to any clause, so they are left out of Inv's
    // parameters (discovery only; Lean checks the result).
    let live = live_header(&all, n, nhw);
    let mut params = xs.clone();
    params.extend(live.iter().map(|&k| hs[k as usize].clone()));
    params.extend(ss.iter().cloned());
    let sig = vec!["Int"; params.len()].join(" ");
    let env_entry = |e: &Word| match e {
        Word::Arg { i } if *i < n => xs[*i as usize].clone(),
        Word::Arg { .. } => "0".into(),
        Word::Init { slot } => format!("s{slot}"),
        _ => String::new(),
    };
    let env_iter = |e: &Word| match e {
        Word::Arg { i } if *i < n => xs[*i as usize].clone(),
        Word::Arg { i } if i - n < nhw => hs[(i - n) as usize].clone(),
        Word::Arg { .. } => "0".into(),
        Word::Init { slot } => format!("s{slot}"),
        _ => String::new(),
    };
    let inv_cur = format!("(Inv {})", params.join(" "));
    let mut out = vec!["(set-logic HORN)".to_string(), format!("(declare-fun Inv ({sig}) Bool)")];
    let xss: Vec<String> = xs.iter().chain(&ss).cloned().collect();
    let next = |words: &[Word], env: &dyn Fn(&Word) -> String| -> Result<String, Unsupported> {
        let nxt = live
            .iter()
            .map(|&k| match words.get(k as usize) {
                Some(w) => smt::smt_word(w, env),
                None => Err(Unsupported(format!("back edge without header word {k}"))),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let args: Vec<String> = xs.iter().cloned().chain(nxt).chain(ss.iter().cloned()).collect();
        Ok(format!("(Inv {})", args.join(" ")))
    };
    for l in le {
        let mut body = rng(&xss);
        for f in facts_f(&l.facts) {
            body.push(smt::smt_f(&f, &env_entry)?);
        }
        match &l.out {
            Out::Back { words } => out.push(clause(&xss, &body, &next(words, &env_entry)?)),
            Out::Exit { tree } => query(&xss, &body, tree, t, &env_entry, &mut out)?,
        }
    }
    for l in li {
        let mut body = rng(&params);
        body.push(inv_cur.clone());
        for f in facts_f(&l.facts) {
            body.push(smt::smt_f(&f, &env_iter)?);
        }
        match &l.out {
            Out::Back { words } => out.push(clause(&params, &body, &next(words, &env_iter)?)),
            Out::Exit { tree } => query(&params, &body, tree, t, &env_iter, &mut out)?,
        }
    }
    out.push("(check-sat)".into());
    out.push("(get-model)".into());
    Ok(Chc { text: out.join("\n") + "\n", params, slots, live })
}

/// Spacer's answer and its interpretation of `Inv`.
#[derive(Clone, Debug)]
pub struct SpacerAnswer {
    /// `sat`, `unsat`, `unknown`, `sat (no model)`, `no answer`, …
    pub status: String,
    /// The model, when Spacer gave one.
    pub model: Option<Model>,
    /// The clauses asked.
    pub chc: Chc,
}

/// Runs Spacer on the Horn clauses.
pub fn spacer(
    z3: &Z3,
    le: &[Leaf],
    li: &[Leaf],
    n: u32,
    nhw: u32,
    t: &Tree,
    timeout: u32,
) -> Result<SpacerAnswer, Unsupported> {
    let chc = chc(le, li, n, nhw, t)?;
    let out = z3.run(&chc.text, timeout);
    let first = smt::first_line(&out);
    if first != "sat" {
        let status = if first.is_empty() { "no answer".into() } else { first.to_string() };
        return Ok(SpacerAnswer { status, model: None, chc });
    }
    for s in smt::sexp_parse(&out)? {
        for d in s.list().unwrap_or_default() {
            let Some(d) = d.list() else { continue };
            if d.len() >= 5 && d[0].atom() == Some("define-fun") && d[1].atom() == Some("Inv") {
                let formals = d[2]
                    .list()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|p| p.list().and_then(|p| p.first()).map(ToString::to_string))
                    .collect();
                let model = Model { formals, body: d[4].clone() };
                return Ok(SpacerAnswer { status: "sat".into(), model: Some(model), chc });
            }
        }
    }
    Ok(SpacerAnswer { status: "sat (no model)".into(), model: None, chc })
}

/// Measure candidates: header words every back edge lowers by a constant, exit-test differences
/// (bound - h for h counting up), then `0 - h` and `h` for every header word.
pub fn measure_cands(n: u32, nhw: u32, li: &[Leaf]) -> Vec<Word> {
    let mut out = vec![];
    let backs: Vec<&Vec<Word>> = li
        .iter()
        .filter_map(|l| match &l.out {
            Out::Back { words } => Some(words),
            Out::Exit { .. } => None,
        })
        .collect();
    for k in 0..nhw {
        let h = Word::arg(n + k);
        let lowers = |b: &&Vec<Word>| {
            matches!(b.get(k as usize), Some(Word::Bin { op: BinOp::Sub, a, b: c })
                if **a == h && matches!(**c, Word::Lit { .. }))
        };
        if !backs.is_empty() && backs.iter().all(lowers) {
            out.push(h);
        }
    }
    for l in li {
        for f in &l.facts {
            if let Word::Bin { op: BinOp::Lt, a, b } = &f.e
                && matches!(**a, Word::Arg { i } if i >= n)
            {
                out.push(Word::bin(BinOp::Sub, (**b).clone(), (**a).clone()));
            }
        }
    }
    for k in 0..nhw {
        out.push(Word::bin(BinOp::Sub, Word::num(0), Word::arg(n + k)));
    }
    for k in 0..nhw {
        out.push(Word::arg(n + k));
    }
    dedup(out)
}

/// The fixed context of one loop's inference.
pub struct Ctx<'a> {
    /// The solver.
    pub z3: &'a Z3,
    /// The number of call words.
    pub n: u32,
    /// The number of header words.
    pub nhw: u32,
    /// The cut's cases.
    pub cases: &'a [Vec<Fact>],
    /// The property.
    pub t: &'a Tree,
    /// The entry leaves.
    pub le: &'a [Leaf],
    /// The iteration leaves.
    pub li: &'a [Leaf],
    /// The log.
    pub log: Vec<String>,
}

const SEQ_TIMEOUT: u32 = 30;

impl Ctx<'_> {
    fn seqs(&self, inv: &[Fm], mu: &Word) -> Vec<Seq> {
        all_seqs(self.n, self.cases, self.t, self.le, self.li, inv, mu)
    }

    fn check(&self, s: &Seq) -> SeqStatus {
        smt::check_seq(self.z3, &s.hyps, s.goal.as_ref(), SEQ_TIMEOUT)
    }

    /// Drops conjuncts whose initiation or preservation sequent z3 does not prove, until none fails
    /// (the rest is inductive in the Lean sequents' sliced form).
    pub fn houdini(&mut self, mut inv: Vec<Fm>) -> Vec<Fm> {
        loop {
            let mut bad = BTreeSet::new();
            for s in self.seqs(&inv, &Word::num(0)) {
                let Some(fi) = s.conjunct else { continue };
                let st = self.check(&s);
                if st != SeqStatus::Valid {
                    bad.insert(fi);
                    let line = format!(
                        "  houdini: drop I[{fi}] = {}: {}: {} {}",
                        fmt_f(&inv[fi]),
                        s.kind,
                        st.name(),
                        status_detail(&st)
                    );
                    self.log.push(line);
                }
            }
            if bad.is_empty() {
                return inv;
            }
            inv = inv
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !bad.contains(i))
                .map(|(_, f)| f)
                .collect();
        }
    }

    /// The first measure candidate that falls on every back edge.
    pub fn find_measure(&mut self, inv: &[Fm]) -> Option<Word> {
        for mu in measure_cands(self.n, self.nhw, self.li) {
            let ok = self
                .seqs(inv, &mu)
                .iter()
                .filter(|s| s.kind.starts_with("decrease"))
                .all(|s| self.check(s) == SeqStatus::Valid);
            let verdict = if ok { "falls on every back edge" } else { "rejected" };
            self.log.push(format!("  measure candidate {}: {verdict}", fmt_w(&mu)));
            if ok {
                return Some(mu);
            }
        }
        None
    }

    /// z3 on every sequent (identical sequents once each): the sequents and the failures.
    pub fn check_all(&self, inv: &[Fm], mu: &Word) -> (Vec<Seq>, Vec<Failure>) {
        let seqs = self.seqs(inv, mu);
        let mut seen = std::collections::HashSet::new();
        let mut fails = vec![];
        for s in &seqs {
            if !seen.insert((s.hyps.clone(), s.goal.clone())) {
                continue;
            }
            let st = self.check(s);
            if st != SeqStatus::Valid {
                fails.push(Failure {
                    kind: s.kind.clone(),
                    goal: s.goal.as_ref().map_or_else(|| "false".into(), fmt_f),
                    hyps: s.hyps.iter().map(fmt_f).collect(),
                    status: st,
                });
            }
        }
        (seqs, fails)
    }
}

fn status_detail(st: &SeqStatus) -> String {
    match st {
        SeqStatus::Valid => "None".into(),
        SeqStatus::Unknown(why) => why.clone(),
        SeqStatus::Invalid(cex) => {
            let items: Vec<String> = cex.iter().map(|(k, v)| format!("'{k}': {v}")).collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

/// A sequent z3 does not prove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Its task kind.
    pub kind: String,
    /// z3's verdict (with the counterexample valuation when invalid).
    pub status: SeqStatus,
    /// The goal.
    pub goal: String,
    /// The hypotheses.
    pub hyps: Vec<String>,
}

impl Failure {
    fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "status": self.status.name(),
            "goal": self.goal,
            "hyps": self.hyps,
            "counterexample": cex_json(&self.status),
        })
    }
}

/// One engine's part of the report. Its fields are written in this order, each only once the
/// engine reaches it: Spacer's status and dropped atoms, the inductive formulas, the measure and
/// the failed sequents, then the verdict.
#[derive(Clone, Debug, Default, Serialize)]
struct EngineReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dropped: Option<Vec<(String, String)>>,
    #[serde(rename = "I_math", skip_serializing_if = "Option::is_none")]
    i_math: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mu_math: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<usize>,
    verdict: &'static str,
}

/// Each engine's report, by name, in the order the engines ran.
#[derive(Debug, Default)]
struct EngineReports(Vec<(&'static str, EngineReport)>);

impl EngineReports {
    /// Records an engine's report, replacing an earlier one of the same engine.
    fn put(&mut self, name: &'static str, rep: EngineReport) {
        match self.0.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = rep,
            None => self.0.push((name, rep)),
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The reports as the report's `engines` object.
    fn to_json(&self) -> Value {
        Value::Object(
            self.0
                .iter()
                .map(|(n, r)| {
                    ((*n).into(), serde_json::to_value(r).expect("the report serializes"))
                })
                .collect(),
        )
    }

    /// Each engine's verdict, by name.
    fn verdicts(&self) -> Vec<(String, Value)> {
        self.0.iter().map(|(n, r)| ((*n).into(), r.verdict.into())).collect()
    }
}

fn z_json(z: &Z) -> Value {
    Value::String(z.to_string())
}

fn cex_json(st: &SeqStatus) -> Value {
    match st {
        SeqStatus::Valid => Value::Null,
        SeqStatus::Unknown(why) => Value::String(why.clone()),
        SeqStatus::Invalid(cex) => {
            Value::Object(cex.iter().map(|(k, v)| (k.clone(), z_json(v))).collect())
        }
    }
}

/// How a concrete call ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    /// Whether it succeeds.
    pub success: bool,
    /// The output bytes.
    pub output: Vec<u8>,
    /// The storage writes, when it succeeds.
    pub writes: Vec<(U256, U256)>,
}

fn decimal(bytes: &[u8]) -> String {
    let mut digits = vec![0u8];
    for &b in bytes {
        let mut carry = b as u32;
        for d in &mut digits {
            let x = *d as u32 * 256 + carry;
            *d = (x % 10) as u8;
            carry = x / 10;
        }
        while carry > 0 {
            digits.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    digits.iter().rev().map(|d| char::from(b'0' + d)).collect()
}

impl End {
    // A concrete call starts with zero storage. Writes.store uses the first match, so a zero
    // shadows older writes to the same slot. Neither a write of the initial value nor the order
    // of writes to distinct slots distinguishes two observations.
    fn storage(&self) -> BTreeMap<U256, U256> {
        let mut slots = BTreeMap::new();
        for &(key, value) in &self.writes {
            slots.entry(key).or_insert(value);
        }
        slots.retain(|_, v| !v.is_zero());
        slots
    }

    fn differs(&self, other: &Self) -> bool {
        self.success != other.success
            || self.output != other.output
            || self.storage() != other.storage()
    }

    fn to_json(&self) -> Value {
        json!({
            "success": self.success,
            "output": if self.output.is_empty() { Value::Null } else { Value::String(decimal(&self.output)) },
            "writes": self.writes.iter().map(|(k, v)| json!([k.to_string(), v.to_string()])).collect::<Vec<_>>(),
        })
    }
}

/// The end of a tree at a valuation.
pub fn eval_tree(mut t: &Tree, vals: &[U256]) -> Result<End, Unsupported> {
    while let Tree::Ite { c, t: a, e } = t {
        t = if weval(c, vals)?.is_zero() { e } else { a };
    }
    let Tree::Halt { ok, out, writes, .. } = t else { unreachable!() };
    let output = out
        .iter()
        .map(|b| match b {
            OByte::Lit { b } => Ok(*b),
            OByte::ByteOf { e, i } => {
                let n = weval(e, vals)?;
                Ok(if *i < 32 { n.byte(31 - *i as usize) } else { 0 })
            }
        })
        .collect::<Result<_, Unsupported>>()?;
    let writes = if *ok {
        writes
            .iter()
            .map(|(k, v)| Ok((weval(k, vals)?, weval(v, vals)?)))
            .collect::<Result<_, Unsupported>>()?
    } else {
        vec![]
    };
    Ok(End { success: *ok, output, writes })
}

fn leaf_at<'a>(ls: &'a [Leaf], vals: &[U256]) -> Result<Option<&'a Out>, Unsupported> {
    for l in ls {
        let mut all = true;
        for f in &l.facts {
            if weval(&f.e, vals)?.is_zero() != !f.b {
                all = false;
                break;
            }
        }
        if all {
            return Ok(Some(&l.out));
        }
    }
    Ok(None)
}

/// A call whose run of the leaves ends differently from the property: a concrete trace refuting
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Counterexample {
    /// The call's words.
    pub call: Vec<U256>,
    /// The iterations run.
    pub iterations: usize,
    /// How the leaves end.
    pub mir: End,
    /// What the property says.
    pub property: End,
}

impl Counterexample {
    fn to_json(&self) -> Value {
        json!({
            "call": self.call.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "iterations": self.iterations,
            "mir": self.mir.to_json(),
            "property": self.property.to_json(),
        })
    }
}

const FUEL: usize = 64;

/// The first call (of `calls`) whose run of the leaves ends differently from `t`.
pub fn concrete_cex(
    le: &[Leaf],
    li: &[Leaf],
    t: &Tree,
    calls: &[Vec<U256>],
) -> Option<Counterexample> {
    // NOTE: a word the evaluator does not handle (a hash) ends the search with no trace.
    let run = |args: &Vec<U256>| -> Result<Option<Counterexample>, Unsupported> {
        let mut o = leaf_at(le, args)?;
        let mut vals = args.clone();
        let mut steps = 0;
        while let Some(Out::Back { words }) = o {
            if steps >= FUEL {
                break;
            }
            let next = words.iter().map(|e| weval(e, &vals)).collect::<Result<Vec<_>, _>>()?;
            vals = args.iter().copied().chain(next).collect();
            o = leaf_at(li, &vals)?;
            steps += 1;
        }
        let Some(Out::Exit { tree }) = o else { return Ok(None) };
        let (end, want) = (eval_tree(tree, &vals)?, eval_tree(t, args)?);
        Ok(end.differs(&want).then(|| Counterexample {
            call: args.clone(),
            iterations: steps,
            mir: end,
            property: want,
        }))
    };
    for args in calls {
        match run(args) {
            Ok(Some(c)) => return Some(c),
            Ok(None) => {}
            Err(_) => return None,
        }
    }
    None
}

fn subterms(e: &Word) -> Vec<&Word> {
    let mut out = vec![e];
    match e {
        Word::Un { a, .. } => out.extend(subterms(a)),
        Word::Bin { a, b, .. } => {
            out.extend(subterms(a));
            out.extend(subterms(b));
        }
        Word::Sel { c, a, b } => {
            out.extend(subterms(c));
            out.extend(subterms(a));
            out.extend(subterms(b));
        }
        Word::Sinit { k } => out.extend(subterms(k)),
        _ => {}
    }
    out
}

/// A word of the call alone: literals and the call's first `n` words.
pub fn call_only(n: u32, e: &Word) -> bool {
    subterms(e).into_iter().all(|x| match x {
        Word::Lit { .. } => true,
        Word::Arg { i } => *i < n,
        Word::Init { .. } | Word::Sinit { .. } | Word::Caller | Word::Hash { .. } => false,
        _ => true,
    })
}

/// The header valuations a concrete call reaches by the leaves (as `EmitSeq.traceFrom`).
pub fn run_leaves(le: &[Leaf], li: &[Leaf], args: &[U256]) -> Result<Vec<Vec<U256>>, Unsupported> {
    let mut out = vec![];
    let mut o = leaf_at(le, args)?;
    let mut vals = args.to_vec();
    while let Some(Out::Back { words }) = o {
        if out.len() >= FUEL {
            break;
        }
        let next = words.iter().map(|e| weval(e, &vals)).collect::<Result<Vec<_>, _>>()?;
        vals = args.iter().copied().chain(next).collect();
        out.push(vals.clone());
        o = leaf_at(li, &vals)?;
    }
    Ok(out)
}

/// Candidate bounds of each header word `h`: `lo <= h` and `h <= hi`, drawn from the thresholds
/// (0, the call's words, every literal and call-only word of a fact or a back edge, and the bounds
/// of the exit tests), and `h = e` for a word every back edge keeps; those a concrete run of the
/// leaves refutes are dropped. Houdini then keeps the greatest inductive subset: the abstract
/// fixpoint of the interval domain over these thresholds.
pub fn interval_cands(
    n: u32,
    nhw: u32,
    le: &[Leaf],
    li: &[Leaf],
    calls: &[Vec<U256>],
) -> Result<Vec<Fm>, Unsupported> {
    let half = U256::from(1) << 255;
    let mut th: Vec<Word> = vec![Word::num(0)];
    th.extend((0..n).map(Word::arg));
    for l in le.iter().chain(li) {
        let mut ws: Vec<&Word> = l.facts.iter().map(|f| &f.e).collect();
        let backs: &[Word] = match &l.out {
            Out::Back { words } => words,
            Out::Exit { .. } => &[],
        };
        ws.extend(backs);
        for w in ws {
            for x in subterms(w) {
                match x {
                    Word::Lit { n: v } if *v < half => th.push(x.clone()),
                    Word::Bin { op: BinOp::Lt | BinOp::Gt, a, b } => {
                        if call_only(n, b) {
                            th.push((**b).clone());
                        } else if call_only(n, a) {
                            th.push((**a).clone());
                        }
                    }
                    _ => {}
                }
            }
            th.extend(backs.iter().filter(|w| call_only(n, w)).cloned());
        }
    }
    let th = dedup(th);
    let mut cands = vec![];
    let backs: Vec<&Vec<Word>> = li
        .iter()
        .filter_map(|l| match &l.out {
            Out::Back { words } => Some(words),
            Out::Exit { .. } => None,
        })
        .collect();
    for k in 0..nhw {
        let h = Word::arg(n + k);
        cands.extend(
            th.iter().filter(|t| **t != Word::num(0)).map(|t| Fm::Le(t.clone(), h.clone())),
        );
        cands.extend(th.iter().map(|t| Fm::Le(h.clone(), t.clone())));
        if !backs.is_empty() && backs.iter().all(|b| b.get(k as usize) == Some(&h)) {
            let ents: Vec<&Word> = le
                .iter()
                .filter_map(|l| match &l.out {
                    Out::Back { words } => words.get(k as usize),
                    Out::Exit { .. } => None,
                })
                .collect();
            if !ents.is_empty() && ents.iter().all(|e| *e == ents[0]) && call_only(n, ents[0]) {
                cands.push(Fm::Eq(h.clone(), ents[0].clone()));
            }
        }
    }
    let mut trace = vec![];
    for c in calls {
        trace.extend(run_leaves(le, li, c)?);
    }
    let mut out = vec![];
    for f in dedup(cands) {
        let mut ok = true;
        for v in &trace {
            if !f.holds(v)? {
                ok = false;
                break;
            }
        }
        if ok {
            out.push(f);
        }
    }
    Ok(out)
}

/// A discovery engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Spacer on the Horn clauses.
    Spacer,
    /// Interval bounds with thresholds, then Houdini.
    Interval,
}

impl Engine {
    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Spacer => "spacer",
            Self::Interval => "interval",
        }
    }

    /// The engine of a name.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "spacer" => Some(Self::Spacer),
            "interval" => Some(Self::Interval),
            _ => None,
        }
    }
}

/// The property, for leaves that carry no tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The call succeeds, returns argument `i` as one word and writes and logs nothing.
    ReturnsArg(u32),
    /// The same, returning argument `i` plus `c`.
    ReturnsArgPlus(u32, U256),
    /// A tree.
    Tree(Tree),
}

impl Target {
    /// `returns-arg:i` or `returns-arg-plus:i:c`.
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(i) = s.strip_prefix("returns-arg:") {
            return i.parse().ok().map(Self::ReturnsArg);
        }
        let rest = s.strip_prefix("returns-arg-plus:")?;
        let (i, c) = rest.split_once(':')?;
        Some(Self::ReturnsArgPlus(i.parse().ok()?, c.parse().ok()?))
    }

    /// The tree.
    pub fn tree(&self) -> Tree {
        let word_out = |w: Word| Tree::Halt {
            ok: true,
            out: (0..32).map(|i| OByte::ByteOf { e: w.clone(), i }).collect(),
            writes: vec![],
            logs: 0,
        };
        match self {
            Self::ReturnsArg(i) => word_out(Word::arg(*i)),
            Self::ReturnsArgPlus(i, c) => {
                word_out(Word::bin(BinOp::Add, Word::arg(*i), Word::lit(*c)))
            }
            Self::Tree(t) => t.clone(),
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::ReturnsArg(i) => format!("returns-arg:{i}"),
            Self::ReturnsArgPlus(i, c) => format!("returns-arg-plus:{i}:{c}"),
            Self::Tree(_) => "tree".into(),
        }
    }
}

/// What to run.
#[derive(Clone, Debug)]
pub struct Options {
    /// The solver.
    pub z3: Z3,
    /// The property, only for leaves that carry no tree.
    pub target: Option<Target>,
    /// A candidate to screen instead of discovering (its measure is searched for when absent).
    pub candidate: Option<(Vec<Fm>, Option<Word>)>,
    /// The engines, in order.
    pub engines: Vec<Engine>,
    /// Spacer's timeout in seconds.
    pub timeout: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            z3: Z3::default(),
            target: None,
            candidate: None,
            engines: vec![Engine::Spacer, Engine::Interval],
            timeout: 60,
        }
    }
}

/// What the inference ends with.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The report (`loop infer 1`), with its formulas and measure in the positional JSON.
    pub report: J,
    /// The invariant and measure, when every sequent screens valid.
    pub found: Option<(Vec<Fm>, Word)>,
    /// Which engine found it (or `candidate`).
    pub source: Option<String>,
    /// What happened, line by line.
    pub log: Vec<String>,
}

impl Outcome {
    /// The exit code the old tool gave: 0 when found, else 2.
    pub fn code(&self) -> i32 {
        if self.found.is_some() { 0 } else { 2 }
    }

    /// The candidate file the Lean generators read during the transition (`loop infer candidate
    /// 1`), its words' integers as JSON numbers of any size.
    pub fn candidate_json(&self) -> Option<J> {
        let (inv, mu) = self.found.as_ref()?;
        let lean: Result<Vec<String>, _> = inv.iter().map(lean_f).collect();
        let mut c = J::from(json!({
            "format": "loop infer candidate 1",
            "source": self.source,
            "I_lean": lean.ok().map(|l| format!("[{}]", l.join(", "))),
            "mu_lean": lean_w(mu).ok(),
            "I_math": inv.iter().map(fmt_f).collect::<Vec<_>>(),
            "mu_math": fmt_w(mu),
        }));
        c.insert("I", J::Arr(inv.iter().map(legacy_value).collect()));
        c.insert("mu", word_value(mu));
        Some(c)
    }

    /// The schema's invariant.
    pub fn invariant(&self) -> Option<Invariant> {
        let (inv, mu) = self.found.as_ref()?;
        Some(Invariant {
            conjuncts: inv.iter().map(Fm::to_schema).collect(),
            measure: mu.to_schema(),
        })
    }
}

/// A formula's positional JSON value (`["le", a, b]`), integers as JSON numbers of any size, as
/// Python's `json` writes them.
pub fn legacy_value(f: &Fm) -> J {
    let tag = |t: &str, mut xs: Vec<J>| {
        xs.insert(0, J::Str(t.into()));
        J::Arr(xs)
    };
    match f {
        Fm::Fact(e, b) => tag("fact", vec![e.legacy_json(), J::Bool(*b)]),
        Fm::Le(a, b) => tag("le", vec![a.legacy_json(), b.legacy_json()]),
        Fm::Lt(a, b) => tag("lt", vec![a.legacy_json(), b.legacy_json()]),
        Fm::Eq(a, b) => tag("eq", vec![a.legacy_json(), b.legacy_json()]),
        Fm::Lin(a, b, c, d) => {
            tag("lin", vec![a.legacy_json(), b.legacy_json(), c.legacy_json(), d.legacy_json()])
        }
        Fm::Or(f, g) => tag("or", vec![legacy_value(f), legacy_value(g)]),
        Fm::Not(f) => tag("not", vec![legacy_value(f)]),
    }
}

/// A word's positional JSON value.
pub fn word_value(w: &Word) -> J {
    w.legacy_json()
}

/// The calls the concrete runs try: every word the same, 0, 1, 2, 3, 7 and 2^256 - 1.
pub fn calls(n: u32) -> Vec<Vec<U256>> {
    [U256::ZERO, U256::from(1), U256::from(2), U256::from(3), U256::from(7), U256::MAX]
        .into_iter()
        .map(|v| vec![v; n as usize])
        .collect()
}

fn discover(
    ctx: &mut Ctx<'_>,
    engine: Engine,
    timeout: u32,
    engines: &mut EngineReports,
) -> Option<(Vec<Fm>, Word)> {
    let name = engine.name();
    let mut rep = EngineReport::default();
    let inv = match engine {
        Engine::Spacer => {
            ctx.log.push("spacer: solving the Horn clauses (init, preservation, query: every end is the property)".into());
            let ans = spacer(ctx.z3, ctx.le, ctx.li, ctx.n, ctx.nhw, ctx.t, timeout);
            let ans = match ans {
                Ok(a) => a,
                Err(e) => SpacerAnswer {
                    status: format!("unsupported: {e}"),
                    model: None,
                    chc: Chc { text: String::new(), params: vec![], slots: vec![], live: vec![] },
                },
            };
            rep.status = Some(ans.status.clone());
            let Some(model) = ans.model else {
                if ans.status == "unsat" {
                    rep.verdict = "refuted";
                    ctx.log.push("spacer: unsat: the Horn clauses have no solution, so no invariant over these words makes every end the property (a refutation of this encoding, not of the source)".into());
                } else {
                    rep.verdict = "undecided";
                    ctx.log.push(format!("spacer: {}: no usable model (unknown, timeout or no model): this is a refusal to discover, not a refutation", ans.status));
                }
                engines.put(name, rep);
                return None;
            };
            ctx.log.push(format!("spacer: Inv({}) := {}", model.formals.join(", "), model.body));
            let (inv, dropped) = translate::translate(&model, ctx.n, &ans.chc.live, &ans.chc.slots);
            for (a, why) in &dropped {
                ctx.log.push(format!("  untranslatable atom dropped: {a}: {why}"));
            }
            rep.dropped =
                Some(dropped.iter().map(|(a, w)| (a.to_string(), w.to_string())).collect());
            inv
        }
        Engine::Interval => {
            let inv =
                interval_cands(ctx.n, ctx.nhw, ctx.le, ctx.li, &calls(ctx.n)).unwrap_or_default();
            ctx.log.push(format!(
                "interval: {} candidate bounds survive the concrete runs",
                inv.len()
            ));
            inv
        }
    };
    let inv = ctx.houdini(inv);
    let shown = inv.iter().map(fmt_f).collect::<Vec<_>>().join("; ");
    ctx.log
        .push(format!("{name}: inductive: {}", if shown.is_empty() { "(none)" } else { &shown }));
    let Some(mu) = ctx.find_measure(&inv) else {
        rep.verdict = "no measure";
        ctx.log.push(format!("{name}: no measure falls on every back edge"));
        engines.put(name, rep);
        return None;
    };
    let (_, fails) = ctx.check_all(&inv, &mu);
    rep.i_math = Some(inv.iter().map(fmt_f).collect());
    rep.mu_math = Some(fmt_w(&mu));
    rep.failed = Some(fails.len());
    if !fails.is_empty() {
        rep.verdict = "candidate fails";
        for fl in fails.iter().take(5) {
            ctx.log.push(format!(
                "{name}: FAILED {}: goal {} ({}); counterexample {}",
                fl.kind,
                fl.goal,
                fl.status.name(),
                status_detail(&fl.status)
            ));
        }
        engines.put(name, rep);
        return None;
    }
    rep.verdict = "found";
    engines.put(name, rep);
    Some((inv, mu))
}

/// Why the inference does not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InferError {
    /// The leaves carry no tree and no target is given.
    NoTarget,
}

impl std::fmt::Display for InferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTarget => f.write_str("the leaves carry no tree: give a target"),
        }
    }
}

impl std::error::Error for InferError {}

/// Infers (or, with a candidate, screens) an invariant and a measure for the leaves.
pub fn infer(leaves: &LoopLeaves, opts: &Options) -> Result<Outcome, InferError> {
    let mut report = Map::new();
    report.insert("format".into(), "loop infer 1".into());
    report.insert("fn".into(), leaves.function.clone().map_or(Value::Null, Value::String));
    let mut log = vec![];
    let t = match (&leaves.tree, &opts.target) {
        // The leaves carry the tree of the source's own erasure: that is the property, and a
        // separate target would replace it with one the caller chose.
        (Some(_), Some(_)) => {
            log.push(
                "refused: the leaves carry the source's erased tree; --target would replace it"
                    .into(),
            );
            report.insert("refused".into(), "target given for leaves with a source tree".into());
            return Ok(Outcome {
                report: Value::Object(report).into(),
                found: None,
                source: None,
                log,
            });
        }
        (Some(t), None) => {
            let from = leaves.tree_source.as_deref().unwrap_or("leaves file");
            report.insert("target".into(), format!("the source's tree ({from})").into());
            t.clone()
        }
        (None, Some(target)) => {
            report.insert("target".into(), target.describe().into());
            target.tree()
        }
        (None, None) => return Err(InferError::NoTarget),
    };
    let mut ctx = Ctx {
        z3: &opts.z3,
        n: leaves.nargs,
        nhw: leaves.nhw,
        cases: &leaves.cases,
        t: &t,
        le: &leaves.entry,
        li: &leaves.iteration,
        log,
    };
    let calls = calls(leaves.nargs);
    let mut engines = EngineReports::default();
    let mut source = None;
    let found = if let Some((inv, mu)) = &opts.candidate {
        report.insert("source".into(), "candidate".into());
        source = Some("candidate".to_string());
        let mu = mu.clone().or_else(|| ctx.find_measure(inv));
        mu.map(|mu| (inv.clone(), mu))
    } else {
        let mut found = None;
        for &e in &opts.engines {
            found = discover(&mut ctx, e, opts.timeout, &mut engines);
            if found.is_some() {
                report.insert("source".into(), e.name().into());
                source = Some(e.name().to_string());
                break;
            }
        }
        found
    };
    if !engines.is_empty() {
        report.insert("engines".into(), engines.to_json());
    }
    // The formulas and measure go in last, as positional JSON with exact integers.
    let done = |ctx: Ctx<'_>, report: Map<String, Value>, legacy: &[(&str, J)], found, source| {
        let mut report = J::from(Value::Object(report));
        for (k, v) in legacy {
            report.insert(k, v.clone());
        }
        Outcome { report, found, source, log: ctx.log }
    };
    let Some((inv, mu)) = found else {
        if opts.candidate.is_some() {
            ctx.log.push("no measure falls on every back edge".into());
            report.insert("measure".into(), Value::Null);
            return Ok(done(ctx, report, &[], None, None));
        }
        let verdicts = engines.verdicts();
        let refuted = !verdicts.is_empty() && verdicts.iter().all(|(_, v)| v == "refuted");
        let mut discovery = if refuted { "refuted" } else { "undecided" };
        if let Some(cex) = concrete_cex(ctx.le, ctx.li, ctx.t, &calls) {
            discovery = "refuted";
            ctx.log.push(format!(
                "  concrete counterexample: call {:?} after {} iterations: the MIR ends {}, the property says {}",
                cex.call.iter().map(ToString::to_string).collect::<Vec<_>>(),
                cex.iterations,
                cex.mir.to_json(),
                cex.property.to_json()
            ));
            report.insert("counterexample".into(), cex.to_json());
        }
        report.insert("discovery".into(), discovery.into());
        ctx.log.push(format!(
            "no invariant: {discovery} ({})",
            Value::Object(verdicts.into_iter().collect())
        ));
        return Ok(done(ctx, report, &[], None, None));
    };
    let (seqs, fails) = ctx.check_all(&inv, &mu);
    let legacy = [("I", J::Arr(inv.iter().map(legacy_value).collect())), ("mu", word_value(&mu))];
    report.insert("I_math".into(), json!(inv.iter().map(fmt_f).collect::<Vec<_>>()));
    report.insert("mu_math".into(), fmt_w(&mu).into());
    report.insert("sequents".into(), seqs.len().into());
    report.insert("failed".into(), json!(fails.iter().map(Failure::to_json).collect::<Vec<_>>()));
    for fl in &fails {
        ctx.log.push(format!("FAILED {}: goal {} ({})", fl.kind, fl.goal, fl.status.name()));
        ctx.log.push(format!("  hypotheses: {}", fl.hyps.join("; ")));
        ctx.log.push(format!("  counterexample: {}", status_detail(&fl.status)));
    }
    if !fails.is_empty() {
        if let Some(cex) = concrete_cex(ctx.le, ctx.li, ctx.t, &calls) {
            report.insert("concrete".into(), cex.to_json());
        }
        return Ok(done(ctx, report, &legacy, None, None));
    }
    report.insert("discovery".into(), "found".into());
    let n = seqs.len();
    ctx.log.push(format!(
        "all {n} sequents valid by z3 (screening only); I = {:?}, mu = {}",
        inv.iter().map(fmt_f).collect::<Vec<_>>(),
        fmt_w(&mu)
    ));
    Ok(done(ctx, report, &legacy, Some((inv, mu)), source))
}

/// Why no candidate is emitted.
#[derive(Clone, Debug)]
pub struct NoCandidate {
    /// What failed, in words.
    pub reason: String,
    /// The last outcome, when the inference ran.
    pub outcome: Option<Box<Outcome>>,
}

fn no_candidate(reason: impl Into<String>, outcome: Option<Outcome>) -> NoCandidate {
    NoCandidate { reason: reason.into(), outcome: outcome.map(Box::new) }
}

/// The loop a candidate is about: its function (`Contract.f`), that function's selector (which
/// tells apart overloads that share the label) and the loop's index in the contract's
/// `source_facts.loops` (all its loops, not only the function's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopRef {
    /// The function.
    pub function: String,
    /// The function's selector.
    pub selector: u32,
    /// The loop's index in the contract's `source_facts.loops`.
    pub r#loop: u32,
}

impl LoopRef {
    /// Refuses `leaves` (the `what` leaves) unless they name this loop: its function, its
    /// selector and its index. Leaves that name no function or loop, as the positional format's
    /// may, back no candidate.
    fn check(&self, what: &str, leaves: &LoopLeaves) -> Result<(), NoCandidate> {
        let (f, sel, l) = (&self.function, self.selector, self.r#loop);
        match (leaves.function.as_deref(), leaves.selector, leaves.r#loop) {
            (Some(lf), ls, Some(ll)) if lf == f && ls == sel && ll == l => Ok(()),
            (lf, ls, ll) => Err(no_candidate(
                format!(
                    "the {what} leaves are about {} ({ls:#010x}) loop {}, not {f}'s ({sel:#010x}) loop {l}",
                    lf.unwrap_or("an unnamed function"),
                    ll.map_or("(unnamed)".to_string(), |ll| ll.to_string()),
                ),
                None,
            )),
        }
    }
}

/// The MIR loop's candidate (`GenInfer.emit`'s one invariant) for the loop `at`, from leaves
/// that name it (`LoopRef::check`).
pub fn mir_candidate(
    at: &LoopRef,
    leaves: &LoopLeaves,
    opts: &Options,
) -> Result<LoopCandidate, NoCandidate> {
    at.check("MIR", leaves)?;
    let out = infer(leaves, opts).map_err(|e| no_candidate(e.to_string(), None))?;
    let Some(invariant) = out.invariant() else {
        let d = out.report["discovery"].clone();
        return Err(no_candidate(format!("no invariant ({d})"), Some(out)));
    };
    Ok(LoopCandidate {
        function: at.function.clone(),
        r#loop: at.r#loop,
        selector: at.selector,
        source: CandidateSource::Inferred,
        source_invariant: None,
        invariant,
    })
}

/// The while route's candidates (`GenWhile.emit`'s source and target invariants): the source loop's
/// invariant from its `@custom:invariant` annotations when they check, else inferred; the MIR
/// loop's inferred, for the loop `at`: the source and the MIR leaves must both name it
/// (`LoopRef::check`), so no candidate pairs one function's or loop's source with another's MIR.
pub fn while_candidate(
    at: &LoopRef,
    source: &LoopLeaves,
    mir: &LoopLeaves,
    annotations: &[String],
    opts: &Options,
) -> Result<LoopCandidate, NoCandidate> {
    at.check("source", source)?;
    at.check("MIR", mir)?;
    let given = (!annotations.is_empty())
        .then(|| {
            source
                .header
                .as_ref()
                .and_then(|h| annotation::annotated_candidate(annotations, source.nargs, h))
        })
        .flatten();
    let mut from = CandidateSource::Inferred;
    let mut src_inv = None;
    if let Some(inv) = &given {
        let screened =
            infer(source, &Options { candidate: Some((inv.clone(), None)), ..opts.clone() })
                .map_err(|e| no_candidate(e.to_string(), None))?;
        if let Some(i) = screened.invariant() {
            from = CandidateSource::Annotation;
            src_inv = Some(i);
        }
    }
    if src_inv.is_none() {
        let out = infer(source, opts).map_err(|e| no_candidate(e.to_string(), None))?;
        let Some(i) = out.invariant() else {
            let pre = if given.is_some() { "the annotation does not check and " } else { "" };
            return Err(no_candidate(
                format!("no source invariant: {pre}the inference finds none"),
                Some(out),
            ));
        };
        src_inv = Some(i);
    }
    let out = infer(mir, opts).map_err(|e| no_candidate(e.to_string(), None))?;
    let Some(invariant) = out.invariant() else {
        return Err(no_candidate("no MIR invariant for the while erasure's tree", Some(out)));
    };
    Ok(LoopCandidate {
        function: at.function.clone(),
        r#loop: at.r#loop,
        selector: at.selector,
        source: from,
        source_invariant: src_inv,
        invariant,
    })
}
