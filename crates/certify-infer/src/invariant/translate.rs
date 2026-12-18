//! Spacer's interpretation of the invariant translated into `F` formulas.

use super::{
    Fm, Unsupported, Z, dedup, ffalse,
    smt::{Sexp, int_of},
};
use crate::leaves::Word;
use alloy_primitives::U256;
use solar_certify_schema::invariant::BinOp;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
};

/// A linear integer term: each word (keyed by its positional JSON, the order Python's `sorted`
/// gives) with its coefficient, and the constant.
pub type Linear = (BTreeMap<String, (Word, Z)>, Z);

/// `let` bindings substituted. Refused when the result nests deeper than [`crate::MAX_DEPTH`] or
/// has more than [`crate::MAX_NODES`] nodes: bindings that use each other grow it exponentially.
pub fn subst_lets(t: &Sexp) -> Result<Sexp, Unsupported> {
    let mut s = Subst { env: HashMap::new(), nodes: 0 };
    s.go(t, 0).map(Bound::take)
}

/// A substituted term with its height and node count.
struct Bound {
    sexp: Sexp,
    height: usize,
    size: usize,
}

impl Bound {
    /// The term, copied only when a binding still holds it.
    fn take(b: Rc<Self>) -> Sexp {
        Rc::try_unwrap(b).map_or_else(|b| b.sexp.clone(), |b| b.sexp)
    }
}

/// The bindings in scope (innermost last) and the nodes made so far.
struct Subst {
    env: HashMap<String, Vec<Rc<Bound>>>,
    nodes: usize,
}

impl Subst {
    /// `t` substituted, to be placed `depth` lists down. Counts the nodes it makes, a bound value
    /// each time it is used.
    fn go(&mut self, t: &Sexp, depth: usize) -> Result<Rc<Bound>, Unsupported> {
        let (b, made) = match t {
            Sexp::Atom(s) => match self.env.get(s).and_then(|v| v.last()) {
                Some(b) => (b.clone(), b.size),
                None => (Rc::new(Bound { sexp: t.clone(), height: 1, size: 1 }), 1),
            },
            Sexp::List(xs) if xs.len() >= 3 && xs[0].atom() == Some("let") => {
                // The bindings are parallel: every value is substituted in the outer scope.
                let mut bound = vec![];
                for b in xs[1].list().unwrap_or_default() {
                    if let Some([name, val]) =
                        b.list().and_then(|b| b.get(..2)).map(|s| [&s[0], &s[1]])
                        && let Some(name) = name.atom()
                    {
                        bound.push((name.to_string(), self.go(val, 0)?));
                    }
                }
                for (name, b) in &bound {
                    self.env.entry(name.clone()).or_default().push(b.clone());
                }
                let body = self.go(&xs[2], depth);
                for (name, _) in &bound {
                    self.env.get_mut(name).and_then(Vec::pop);
                }
                return body;
            }
            Sexp::List(xs) => {
                let xs = xs.iter().map(|x| self.go(x, depth + 1)).collect::<Result<Vec<_>, _>>()?;
                let height = 1 + xs.iter().map(|b| b.height).max().unwrap_or(0);
                let size = 1 + xs.iter().map(|b| b.size).sum::<usize>();
                let sexp = Sexp::List(xs.into_iter().map(Bound::take).collect());
                (Rc::new(Bound { sexp, height, size }), 1)
            }
        };
        if depth + b.height > crate::MAX_DEPTH {
            return Err(Unsupported(format!(
                "the model nests deeper than {} levels once its lets are substituted",
                crate::MAX_DEPTH
            )));
        }
        self.nodes = self.nodes.saturating_add(made);
        if self.nodes > crate::MAX_NODES {
            return Err(Unsupported(format!(
                "the model has more than {} nodes once its lets are substituted",
                crate::MAX_NODES
            )));
        }
        Ok(b)
    }
}

fn add_into(acc: &mut BTreeMap<String, (Word, Z)>, m: BTreeMap<String, (Word, Z)>, sign: Z) {
    for (k, (w, a)) in m {
        let e = acc.entry(k).or_insert((w, Z::ZERO));
        e.1 += sign * a;
    }
}

/// A linear integer term; `var` maps a symbol to its word.
pub fn linear(
    t: &Sexp,
    var: &dyn Fn(&str) -> Result<Word, Unsupported>,
) -> Result<Linear, Unsupported> {
    match t {
        Sexp::Atom(s) => {
            if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
                return Ok((
                    BTreeMap::new(),
                    Z::from_dec_str(s).map_err(|e| Unsupported(e.to_string()))?,
                ));
            }
            let w = var(s)?;
            Ok((BTreeMap::from([(w.legacy(), (w, Z::ONE))]), Z::ZERO))
        }
        Sexp::List(xs) => {
            let op = xs.first().and_then(Sexp::atom).unwrap_or("");
            match op {
                "+" => {
                    let (mut acc, mut c) = (BTreeMap::new(), Z::ZERO);
                    for x in &xs[1..] {
                        let (m, k) = linear(x, var)?;
                        c += k;
                        add_into(&mut acc, m, Z::ONE);
                    }
                    Ok((acc, c))
                }
                "-" if xs.len() >= 2 => {
                    let (m, mut k) = linear(&xs[1], var)?;
                    if xs.len() == 2 {
                        return Ok((m.into_iter().map(|(v, (w, a))| (v, (w, -a))).collect(), -k));
                    }
                    let mut acc = m;
                    for x in &xs[2..] {
                        let (m2, k2) = linear(x, var)?;
                        k -= k2;
                        add_into(&mut acc, m2, -Z::ONE);
                    }
                    Ok((acc, k))
                }
                "*" if xs.len() == 3 => {
                    for (i, j) in [(1, 2), (2, 1)] {
                        let Ok(c) = int_of(&xs[i]) else { continue };
                        let (m, k) = linear(&xs[j], var)?;
                        return Ok((
                            m.into_iter().map(|(v, (w, a))| (v, (w, c * a))).collect(),
                            c * k,
                        ));
                    }
                    Err(Unsupported(format!("nonlinear or unknown term {t}")))
                }
                _ => Err(Unsupported(format!("nonlinear or unknown term {t}"))),
            }
        }
    }
}

/// The word sum (`lit 0` for none).
pub fn wsum(ws: &[Word]) -> Word {
    let Some((first, rest)) = ws.split_first() else { return Word::num(0) };
    rest.iter().fold(first.clone(), |acc, w| Word::bin(BinOp::Add, acc, w.clone()))
}

fn lit_z(c: Z) -> Word {
    // NOTE: a constant past 2^256 is reduced modulo 2^256, which WExpr.eval does with every
    // literal.
    let raw = c.unsigned_abs();
    Word::lit(U256::from_limbs_slice(&raw.as_limbs()[..4]))
}

/// `sum m + c` as word lists `(left, right)` with `left - right = sum m + c`, coefficients
/// unrolled.
pub fn sides(m: &BTreeMap<String, (Word, Z)>, c: Z) -> Result<(Vec<Word>, Vec<Word>), Unsupported> {
    let (mut left, mut right) = (vec![], vec![]);
    for (w, a) in m.values() {
        if a.is_zero() {
            continue;
        }
        if a.unsigned_abs() > alloy_primitives::U512::from(4) {
            return Err(Unsupported(format!("coefficient {a}")));
        }
        let times = a.unsigned_abs().to::<usize>();
        let side = if a.is_positive() { &mut left } else { &mut right };
        side.extend(std::iter::repeat_n(w.clone(), times));
    }
    if c.is_positive() {
        left.push(lit_z(c));
    } else if c.is_negative() {
        right.push(lit_z(-c));
    }
    Ok((left, right))
}

/// A comparison of a linear term with 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    /// `<=`.
    Le,
    /// `<`.
    Lt,
    /// `=`.
    Eq,
}

fn pair(xs: &[Word]) -> [Word; 2] {
    if xs.len() <= 2 {
        [xs.first().cloned().unwrap_or(Word::num(0)), xs.get(1).cloned().unwrap_or(Word::num(0))]
    } else {
        [xs[0].clone(), wsum(&xs[1..])]
    }
}

/// The formula `sum m + c op 0`. Sums of more than two words on a side of an equation, and every
/// sum in an inequality, are word additions: exact only without overflow, which the Lean sequents
/// then have to show (or the candidate is dropped).
pub fn atom_f(op: Rel, m: &BTreeMap<String, (Word, Z)>, c: Z) -> Result<Fm, Unsupported> {
    let (left, right) = sides(m, c)?;
    Ok(match op {
        Rel::Eq => {
            let [l0, l1] = pair(&left);
            let [r0, r1] = pair(&right);
            Fm::Lin(l0, r0, r1, l1)
        }
        Rel::Le => Fm::Le(wsum(&left), wsum(&right)),
        Rel::Lt => Fm::Lt(wsum(&left), wsum(&right)),
    })
}

type Atom = (Rel, BTreeMap<String, (Word, Z)>, Z);

/// `(op, m, c)` for `sum m + c op 0`.
pub fn norm_atom(
    t: &[Sexp],
    var: &dyn Fn(&str) -> Result<Word, Unsupported>,
) -> Result<Atom, Unsupported> {
    if t.len() < 3 {
        return Err(Unsupported("not a comparison".into()));
    }
    let op = t[0].atom().unwrap_or("");
    let (ma, ca) = linear(&t[1], var)?;
    let (mb, cb) = linear(&t[2], var)?;
    let mut diff = ma;
    add_into(&mut diff, mb, -Z::ONE);
    diff.retain(|_, (_, k)| !k.is_zero());
    let c = ca - cb;
    let neg =
        |d: BTreeMap<String, (Word, Z)>| d.into_iter().map(|(v, (w, k))| (v, (w, -k))).collect();
    Ok(match op {
        "<=" => (Rel::Le, diff, c),
        "<" => (Rel::Lt, diff, c),
        "=" => (Rel::Eq, diff, c),
        ">=" => (Rel::Le, neg(diff), -c),
        ">" => (Rel::Lt, neg(diff), -c),
        _ => return Err(Unsupported(op.to_string())),
    })
}

fn negated(op: &str) -> Option<&'static str> {
    Some(match op {
        "<=" => ">",
        "<" => ">=",
        ">=" => "<",
        ">" => "<=",
        _ => return None,
    })
}

/// A comparison (possibly under `not`) as `<=` or `=` over the integers: strict comparisons become
/// non-strict by one (Spacer's integers are exact).
pub fn int_atom(
    p: &Sexp,
    var: &dyn Fn(&str) -> Result<Word, Unsupported>,
) -> Result<Atom, Unsupported> {
    let mut items: Vec<Sexp> = p.list().map(<[Sexp]>::to_vec).unwrap_or_default();
    if items.len() >= 2
        && items[0].atom() == Some("not")
        && let Some(inner) = items[1].list()
        && let Some(n) = inner.first().and_then(Sexp::atom).and_then(negated)
    {
        let mut flipped = vec![Sexp::Atom(n.into())];
        flipped.extend(inner[1..].iter().cloned());
        items = flipped;
    }
    let is_cmp = matches!(items.first().and_then(Sexp::atom), Some("<=" | "<" | ">=" | ">" | "="));
    if !is_cmp || items.len() != 3 {
        return Err(Unsupported("not a comparison".into()));
    }
    let (o, m, c) = norm_atom(&items, var)?;
    Ok(if o == Rel::Lt { (Rel::Le, m, c + Z::ONE) } else { (o, m, c) })
}

fn conj_not(fs: Vec<(Fm, usize)>) -> Result<(Fm, usize), Unsupported> {
    // `f₁ ∧ … ∧ fₙ` as `¬(¬f₁ ∨ … ∨ ¬fₙ)`.
    let mut it = fs.into_iter().rev();
    let (last, mut h) = it.next().unwrap();
    let mut acc = Fm::negate(last);
    h = height(h + 1)?;
    for (f, hf) in it {
        h = height((hf + 1).max(h) + 1)?;
        acc = Fm::or(Fm::negate(f), acc);
    }
    Ok((Fm::negate(acc), height(h + 1)?))
}

/// A Boolean term as a formula (`None`: true). Refused when the formula would nest deeper than
/// [`crate::MAX_DEPTH`]: a long `or` or `and` nests one level per operand.
pub fn to_f(
    t: &Sexp,
    var: &dyn Fn(&str) -> Result<Word, Unsupported>,
) -> Result<Option<Fm>, Unsupported> {
    Ok(to_f_depth(t, var)?.map(|(f, _)| f))
}

/// A formula's height, refused past [`crate::MAX_DEPTH`].
fn height(h: usize) -> Result<usize, Unsupported> {
    if h > crate::MAX_DEPTH {
        return Err(Unsupported(format!("formula nested deeper than {} levels", crate::MAX_DEPTH)));
    }
    Ok(h)
}

/// [`to_f`] with the formula's height.
fn to_f_depth(
    t: &Sexp,
    var: &dyn Fn(&str) -> Result<Word, Unsupported>,
) -> Result<Option<(Fm, usize)>, Unsupported> {
    let xs = match t {
        Sexp::Atom(s) if s == "true" => return Ok(None),
        Sexp::Atom(s) if s == "false" => return Ok(Some((ffalse(), 1))),
        Sexp::Atom(s) => return Err(Unsupported(s.clone())),
        Sexp::List(xs) => xs,
    };
    let op = xs.first().and_then(Sexp::atom).unwrap_or("");
    match op {
        "not" if xs.len() >= 2 => {
            let (g, h) =
                to_f_depth(&xs[1], var)?.unwrap_or((Fm::Le(Word::num(0), Word::num(0)), 1));
            Ok(Some((Fm::negate(g), height(h + 1)?)))
        }
        "or" => {
            let fs = xs[1..].iter().map(|x| to_f_depth(x, var)).collect::<Result<Vec<_>, _>>()?;
            if fs.iter().any(Option::is_none) || fs.is_empty() {
                // NOTE: an empty disjunction is false in SMT-LIB; Spacer never writes one.
                return if fs.is_empty() { Ok(Some((ffalse(), 1))) } else { Ok(None) };
            }
            let mut fs: Vec<(Fm, usize)> = fs.into_iter().flatten().collect();
            let (mut acc, mut h) = fs.pop().unwrap();
            while let Some((f, hf)) = fs.pop() {
                h = height(hf.max(h) + 1)?;
                acc = Fm::or(f, acc);
            }
            Ok(Some((acc, h)))
        }
        "and" => {
            let mut fs = vec![];
            for x in &xs[1..] {
                if let Some(f) = to_f_depth(x, var)? {
                    fs.push(f);
                }
            }
            Ok(if fs.is_empty() { None } else { Some(conj_not(fs)?) })
        }
        "<=" | "<" | "=" | ">=" | ">" => {
            let (o, m, c) = norm_atom(xs, var)?;
            if m.is_empty() {
                let ok = match o {
                    Rel::Le => !c.is_positive(),
                    Rel::Lt => c.is_negative(),
                    Rel::Eq => c.is_zero(),
                };
                return Ok(if ok { None } else { Some((ffalse(), 1)) });
            }
            Ok(Some((atom_f(o, &m, c)?, 1)))
        }
        _ => Err(Unsupported(format!("connective {op}"))),
    }
}

/// The conjuncts of nested `and`s.
pub fn conjuncts(t: &Sexp) -> Vec<Sexp> {
    match t {
        Sexp::List(xs) if xs.first().and_then(Sexp::atom) == Some("and") => {
            xs[1..].iter().flat_map(conjuncts).collect()
        }
        _ => vec![t.clone()],
    }
}

/// Spacer's model of `Inv`: its formals and body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// The formal parameters' names.
    pub formals: Vec<String>,
    /// The body.
    pub body: Sexp,
}

/// Spacer's `Inv` as formulas, and the atoms dropped with why. `Inv`'s parameters are the call
/// words, the live header words `live`, then the storage slots.
pub fn translate(
    model: &Model,
    n: u32,
    live: &[u32],
    slots: &[U256],
) -> (Vec<Fm>, Vec<(String, String)>) {
    let body = match subst_lets(&model.body) {
        Ok(b) => b,
        Err(e) => {
            let text: String = model.body.to_string().chars().take(200).collect();
            return (vec![], vec![(text, e.0)]);
        }
    };
    let var = |name: &str| -> Result<Word, Unsupported> {
        let k = model
            .formals
            .iter()
            .position(|f| f == name)
            .ok_or_else(|| Unsupported(format!("free symbol {name}")))?;
        let (n, nl) = (n as usize, live.len());
        Ok(if k < n {
            Word::arg(k as u32)
        } else if k < n + nl {
            Word::arg(n as u32 + live[k - n])
        } else {
            Word::Init { slot: slots[k - n - nl] }
        })
    };
    let mut atoms: Vec<(Atom, Sexp)> = vec![];
    let mut rest = vec![];
    for p in conjuncts(&body) {
        match int_atom(&p, &var) {
            Ok(a) => atoms.push((a, p)),
            Err(_) => rest.push(p),
        }
    }
    let coefs = |m: &BTreeMap<String, (Word, Z)>| -> BTreeMap<String, Z> {
        m.iter().map(|(k, (_, a))| (k.clone(), *a)).collect()
    };
    let mut used: HashSet<usize> = HashSet::new();
    let (mut out, mut dropped) = (vec![], vec![]);
    for (i, ((o, m, c), p)) in atoms.iter().enumerate() {
        if used.contains(&i) {
            continue;
        }
        let neg: BTreeMap<String, Z> = coefs(m).into_iter().map(|(k, a)| (k, -a)).collect();
        let j = (*o == Rel::Le)
            .then(|| {
                atoms.iter().enumerate().position(|(j, ((o2, m2, c2), _))| {
                    j != i && !used.contains(&j) && *o2 == Rel::Le && coefs(m2) == neg && *c2 == -*c
                })
            })
            .flatten();
        let r = if *o == Rel::Eq {
            used.insert(i);
            atom_f(Rel::Eq, m, *c).map(Some)
        } else if let Some(j) = j {
            // L <= 0 and -L <= 0: the equation L = 0, which lin states exactly.
            used.insert(i);
            used.insert(j);
            atom_f(Rel::Eq, m, *c).map(Some)
        } else {
            used.insert(i);
            // c - v <= 0 with c <= 0: every word is at least 0.
            let trivial =
                m.len() == 1 && !c.is_positive() && m.values().all(|(_, k)| *k == -Z::ONE);
            if trivial { Ok(None) } else { atom_f(*o, m, *c).map(Some) }
        };
        match r {
            Ok(Some(f)) => out.push(f),
            Ok(None) => {}
            Err(e) => dropped.push((p.to_string(), e.0)),
        }
    }
    for p in rest {
        match to_f(&p, &var) {
            Ok(Some(f)) => out.push(f),
            Ok(None) => {}
            Err(e) => dropped.push((p.to_string(), e.0)),
        }
    }
    (dedup(out), dropped)
}
