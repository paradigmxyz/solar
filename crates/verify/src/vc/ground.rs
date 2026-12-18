//! Grounded queries: a quantifier-free weakening of a query, tried before the query itself.
//!
//! Under the quantified contract invariants a function assumes (forty to seventy of them in a
//! large contract), z3 spends its whole budget instantiating them and gives no answer, even
//! where the obligation follows from a handful of instances. A grounded query replaces every
//! quantified fact on the path by its instances at the mapping keys the goal reaches: the keys
//! its own reads and writes use, through the definitions of the terms it names, and the fresh
//! constants that stand for the goal's own quantified variables. Facts are only weakened
//! (instances of a true universal statement are true, and a fact that cannot be grounded is
//! dropped), so an unsat grounded query proves the obligation; anything else falls back to the
//! query with the quantifiers. Lemma axioms, which carry their own triggers, stay as they are.
use crate::sexp::Sexp;
use solar_parse::interface::data_structures::map::{FxHashMap, FxHashSet};

/// Index terms by the array they index: (family, level), where family is a base array
/// symbol's name without its `@N` suffix and level counts the selects above it, so
/// `(select (select position@7 i) u)` puts i at (position, 0) and u at (position, 1).
pub(crate) type Indices = FxHashMap<(String, usize), Vec<String>>;

/// Most candidate terms per binder, and instances per quantifier.
const MAX_CANDIDATES: usize = 8;
const MAX_INSTANCES: usize = 64;

pub(crate) fn parse1(t: &str) -> Option<Sexp> {
    crate::sexp::parse(t).next()?.ok()
}

fn family(atom: &str) -> String {
    let a = atom.trim_matches('|');
    a.rsplit_once('@').map_or(a, |(f, _)| f).to_string()
}

/// The (family, level) of an array term.
fn fam_level(a: &Sexp) -> Option<(String, usize)> {
    match a {
        Sexp::Atom(x) => Some((family(x), 0)),
        Sexp::List(items) => match items.first()?.as_atom()? {
            "select" => fam_level(items.get(1)?).map(|(f, l)| (f, l + 1)),
            "store" => fam_level(items.get(1)?),
            "ite" => fam_level(items.get(2)?),
            _ => None,
        },
    }
}

fn collect_atoms(s: &Sexp, out: &mut Vec<String>) {
    match s {
        Sexp::Atom(a) => out.push(a.clone()),
        Sexp::List(items) => items.iter().for_each(|x| collect_atoms(x, out)),
    }
}

/// Adds the index terms of the selects and stores in `s` to `out`, and the atoms it names to
/// `atoms`.
fn scan(s: &Sexp, out: &mut Indices, atoms: &mut Vec<String>) {
    match s {
        Sexp::Atom(a) => atoms.push(a.clone()),
        Sexp::List(items) => {
            if let Some("select" | "store") = items.first().and_then(|h| h.as_atom())
                && let (Some(a), Some(i)) = (items.get(1), items.get(2))
                && let Some(key) = fam_level(a)
            {
                let it = i.to_string();
                let v = out.entry(key).or_default();
                if !v.contains(&it) {
                    v.push(it);
                }
            }
            for x in items {
                scan(x, out, atoms);
            }
        }
    }
}

/// The index terms `goal` reaches, following the definitions `defs` of the symbols it names
/// (at most `budget` bytes of definitions).
pub(crate) fn indices(goal: &Sexp, defs: &FxHashMap<String, String>, mut budget: usize) -> Indices {
    let mut out = Indices::default();
    let mut atoms = vec![];
    scan(goal, &mut out, &mut atoms);
    let mut seen: FxHashSet<String> = FxHashSet::default();
    while let Some(a) = atoms.pop() {
        if !seen.insert(a.clone()) {
            continue;
        }
        let Some(d) = defs.get(&a) else { continue };
        if d.len() > budget {
            continue;
        }
        budget -= d.len();
        if let Some(s) = parse1(d) {
            scan(&s, &mut out, &mut atoms);
        }
    }
    out
}

fn subst(s: &Sexp, m: &FxHashMap<&str, &Sexp>) -> Sexp {
    match s {
        Sexp::Atom(a) => m.get(a.as_str()).map_or_else(|| s.clone(), |t| (*t).clone()),
        Sexp::List(items) => Sexp::List(items.iter().map(|x| subst(x, m)).collect()),
    }
}

/// `s` with atoms `from` replaced by the terms `to`.
pub(crate) fn subst_atoms(s: &Sexp, from: &[String], to: &[String]) -> Sexp {
    let to: Vec<Sexp> = to.iter().map(|t| parse1(t).unwrap_or_else(|| atom(t))).collect();
    let m: FxHashMap<&str, &Sexp> = from.iter().map(String::as_str).zip(&to).collect();
    subst(s, &m)
}

pub(crate) fn has_quant(s: &Sexp) -> bool {
    match s {
        Sexp::Atom(a) => a == "forall" || a == "exists",
        Sexp::List(items) => items.iter().any(has_quant),
    }
}

fn atom(a: &str) -> Sexp {
    Sexp::Atom(a.into())
}

/// The binders of a quantifier, as (name, sort).
fn binders(q: &[Sexp]) -> Option<Vec<(String, String)>> {
    q.get(1)?
        .as_list()?
        .iter()
        .map(|b| {
            let b = b.as_list()?;
            Some((b.first()?.as_atom()?.to_string(), b.get(1)?.as_atom()?.to_string()))
        })
        .collect()
}

/// For each binder, the index terms its direct select positions take in `idx`.
pub(crate) fn candidates(
    body: &Sexp,
    names: &[(String, String)],
    idx: &Indices,
) -> Vec<Vec<String>> {
    fn walk(s: &Sexp, names: &[(String, String)], idx: &Indices, found: &mut [Vec<String>]) {
        let Sexp::List(items) = s else { return };
        if let Some("select" | "store") = items.first().and_then(|h| h.as_atom())
            && let (Some(a), Some(Sexp::Atom(i))) = (items.get(1), items.get(2))
            && let Some(k) = names.iter().position(|(n, _)| n == i)
            && let Some(key) = fam_level(a)
            && let Some(ts) = idx.get(&key)
        {
            for t in ts {
                if !found[k].contains(t) && found[k].len() < MAX_CANDIDATES {
                    found[k].push(t.clone());
                }
            }
        }
        for x in items {
            walk(x, names, idx, found);
        }
    }
    let mut found: Vec<Vec<String>> = vec![vec![]; names.len()];
    walk(body, names, idx, &mut found);
    found
}

/// A quantifier-free formula implied by `s` where it occurs with polarity `pos` (implying it
/// where negative): universal statements in positive positions become their instances at the
/// index terms of `idx`; any quantifier that cannot be grounded drops what holds it.
pub(crate) fn weaken(s: &Sexp, pos: bool, idx: &Indices) -> Sexp {
    let give_up = || atom(if pos { "true" } else { "false" });
    let Sexp::List(items) = s else { return s.clone() };
    if !has_quant(s) {
        return s.clone();
    }
    match items.first().and_then(|h| h.as_atom()) {
        Some("and" | "or") => {
            let mut v = vec![items[0].clone()];
            v.extend(items[1..].iter().map(|x| weaken(x, pos, idx)));
            Sexp::List(v)
        }
        Some("not") if items.len() == 2 => {
            Sexp::List(vec![items[0].clone(), weaken(&items[1], !pos, idx)])
        }
        Some("=>") if items.len() == 3 => Sexp::List(vec![
            items[0].clone(),
            weaken(&items[1], !pos, idx),
            weaken(&items[2], pos, idx),
        ]),
        Some("forall") if pos && items.len() == 3 => {
            let Some(names) = binders(items) else { return give_up() };
            // spec quantifiers carry no patterns; a pattern means a lemma's axiom with its own
            // triggers, which E-matching instantiates cheaply: kept as it is
            if items[2].head() == Some("!") {
                return s.clone();
            }
            if names.iter().any(|(_, s)| s != "Int") {
                return give_up();
            }
            let body = &items[2];
            let cands = candidates(body, &names, idx);
            // The number of instances, given up on once it passes the cap (before it can
            // overflow).
            let n = cands
                .iter()
                .try_fold(1usize, |n, c| n.checked_mul(c.len()).filter(|&n| n <= MAX_INSTANCES));
            if n.is_none_or(|n| n == 0) {
                return give_up();
            }
            let parsed: Vec<Vec<Sexp>> = cands
                .iter()
                .map(|c| c.iter().map(|t| parse1(t).unwrap_or_else(|| atom(t))).collect())
                .collect();
            let mut out = vec![atom("and"), atom("true")];
            let mut pick = vec![0usize; names.len()];
            loop {
                let m: FxHashMap<&str, &Sexp> = names
                    .iter()
                    .zip(&pick)
                    .enumerate()
                    .map(|(k, ((nm, _), &j))| (nm.as_str(), &parsed[k][j]))
                    .collect();
                out.push(weaken(&subst(body, &m), true, idx));
                let mut k = 0;
                loop {
                    if k == pick.len() {
                        return Sexp::List(out);
                    }
                    pick[k] += 1;
                    if pick[k] < parsed[k].len() {
                        break;
                    }
                    pick[k] = 0;
                    k += 1;
                }
            }
        }
        _ => give_up(),
    }
}

/// Whether `skolemize` keeps goal `s`'s meaning, so that a model of the negated skolemized
/// query is a counterexample to `s` itself. It follows `skolemize` case by case: a universal
/// statement's binders become fresh constants (exact), `and` and `or` skolemize each side
/// (exact, the constants being distinct), and an implication weakens its antecedent, which is
/// exact only where the antecedent has no quantifier. Anything else is not.
pub(crate) fn skolem_exact(s: &Sexp) -> bool {
    let Sexp::List(items) = s else { return true };
    if !has_quant(s) {
        return true;
    }
    match items.first().and_then(|h| h.as_atom()) {
        Some("and" | "or") => items[1..].iter().all(skolem_exact),
        Some("=>") if items.len() == 3 => !has_quant(&items[1]) && skolem_exact(&items[2]),
        Some("forall") if items.len() == 3 && items[2].head() != Some("!") => {
            skolem_exact(&items[2])
        }
        _ => false,
    }
}

/// `s` with the universal statements of its conjunctive structure (and, or, the right of =>)
/// proved at fresh constants (`fresh` declares one of a sort), valid only if `s` is, and with the
/// hypotheses on the left of => weakened. None when a quantifier sits anywhere else.
pub(crate) fn skolemize(
    s: &Sexp,
    idx: &Indices,
    fresh: &mut dyn FnMut(&str) -> String,
) -> Option<Sexp> {
    let Sexp::List(items) = s else { return Some(s.clone()) };
    if !has_quant(s) {
        return Some(s.clone());
    }
    match items.first().and_then(|h| h.as_atom()) {
        Some("and" | "or") => {
            let mut v = vec![items[0].clone()];
            for x in &items[1..] {
                v.push(skolemize(x, idx, fresh)?);
            }
            Some(Sexp::List(v))
        }
        Some("=>") if items.len() == 3 => Some(Sexp::List(vec![
            items[0].clone(),
            weaken(&items[1], true, idx),
            skolemize(&items[2], idx, fresh)?,
        ])),
        Some("forall") if items.len() == 3 && items[2].head() != Some("!") => {
            let names = binders(items)?;
            let consts: Vec<Sexp> = names.iter().map(|(_, sort)| atom(&fresh(sort))).collect();
            let m: FxHashMap<&str, &Sexp> =
                names.iter().zip(&consts).map(|((n, _), c)| (n.as_str(), c)).collect();
            skolemize(&subst(&items[2], &m), idx, fresh)
        }
        _ => None,
    }
}

/// The activation symbols of the quantified facts (keys of `qfacts`) that guard `guard` holds,
/// through the definitions of the guard symbols it is built from.
pub(crate) fn path_facts<V>(
    guard: &str,
    defs: &FxHashMap<String, String>,
    qfacts: &FxHashMap<String, V>,
) -> Vec<String> {
    let mut out = vec![];
    let mut stack = vec![];
    match parse1(guard) {
        Some(s) => collect_atoms(&s, &mut stack),
        None => return out,
    }
    let mut seen = FxHashSet::default();
    while let Some(a) = stack.pop() {
        if !seen.insert(a.clone()) {
            continue;
        }
        if qfacts.contains_key(&a) {
            out.push(a);
            continue;
        }
        if !a.starts_with("|g@") {
            continue;
        }
        if let Some(d) = defs.get(&a).and_then(|d| parse1(d)) {
            collect_atoms(&d, &mut stack);
        }
    }
    out.sort();
    out
}

/// The paths (child indices) to the universal statements of `s` in positive positions reached
/// through and, or and the right of =>: the quantifiers a model check can instantiate.
pub(crate) fn outer_foralls(s: &Sexp) -> Vec<Vec<usize>> {
    fn go(s: &Sexp, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        let Sexp::List(items) = s else { return };
        if !has_quant(s) {
            return;
        }
        match items.first().and_then(|h| h.as_atom()) {
            Some("forall") if items.len() == 3 => out.push(path.clone()),
            Some("and" | "or") => {
                for (k, x) in items.iter().enumerate().skip(1) {
                    path.push(k);
                    go(x, path, out);
                    path.pop();
                }
            }
            Some("=>") if items.len() == 3 => {
                path.push(2);
                go(&items[2], path, out);
                path.pop();
            }
            _ => {}
        }
    }
    let mut out = vec![];
    go(s, &mut vec![], &mut out);
    out
}

/// The subterm of `s` at `path`.
pub(crate) fn node_at<'s>(s: &'s Sexp, path: &[usize]) -> Option<&'s Sexp> {
    path.iter().try_fold(s, |n, &k| n.as_list()?.get(k))
}

/// `s` with the subterm at `path` replaced by `new`.
pub(crate) fn replace_at(s: &Sexp, path: &[usize], new: Sexp) -> Sexp {
    match (path.split_first(), s) {
        (None, _) => new,
        (Some((&k, rest)), Sexp::List(items)) if k < items.len() => {
            let mut v = items.clone();
            v[k] = replace_at(&items[k], rest, new);
            Sexp::List(v)
        }
        _ => s.clone(),
    }
}

/// `s` with every positive universal statement but the one at `keep` replaced by true: the
/// part of a fact one quantifier is responsible for.
pub(crate) fn only_forall(s: &Sexp, paths: &[Vec<usize>], keep: usize) -> Sexp {
    let mut out = s.clone();
    for (k, p) in paths.iter().enumerate() {
        if k != keep {
            out = replace_at(&out, p, atom("true"));
        }
    }
    out
}

/// The binders of universal statement `q` (as (name, sort)) and its body without attributes.
pub(crate) fn forall_parts(q: &Sexp) -> Option<(Vec<(String, String)>, &Sexp)> {
    let items = q.as_list()?;
    if items.first()?.as_atom()? != "forall" || items.len() != 3 {
        return None;
    }
    let names = binders(items)?;
    let mut body = &items[2];
    if body.head() == Some("!") {
        body = body.as_list()?.get(1)?;
    }
    Some((names, body))
}

/// `body` with binder `names` replaced by the terms `to`.
pub(crate) fn instantiate(body: &Sexp, names: &[(String, String)], to: &[Sexp]) -> Sexp {
    let m: FxHashMap<&str, &Sexp> = names.iter().map(|(n, _)| n.as_str()).zip(to).collect();
    subst(body, &m)
}

/// A quantifier-free formula that implies the universal statement `binders`/`body` when it is
/// a frame condition: `forall a.. :: H ==> F(A[a]..) == F(B[a]..)` (conjunctions of such
/// equalities, A and B free of the binders). Its strengthening equates the arrays except at the
/// keys H excludes for the first binder (`a != t`), `A == store(B, t, A[t])`, and drops the
/// rest of H. A model of a query with it in place of the statement satisfies the statement,
/// which instances never settle when a havocked array differs from the old one at fresh keys.
pub(crate) fn frame_strengthening(binders: &[(String, String)], body: &Sexp) -> Option<Sexp> {
    let names: Vec<&str> = binders.iter().map(|(n, _)| n.as_str()).collect();
    let mentions = |s: &Sexp| {
        let mut v = vec![];
        collect_atoms(s, &mut v);
        v.iter().any(|a| names.contains(&a.as_str()))
    };
    let mut hyps = vec![];
    let mut concl = body;
    while concl.head() == Some("=>") {
        let items = concl.as_list()?;
        if items.len() != 3 {
            return None;
        }
        hyps.push(&items[1]);
        concl = &items[2];
    }
    fn conjuncts<'s>(s: &'s Sexp, out: &mut Vec<&'s Sexp>) {
        if s.head() == Some("and") {
            s.as_list().unwrap()[1..].iter().for_each(|x| conjuncts(x, out));
        } else if s.as_atom() != Some("true") {
            out.push(s);
        }
    }
    let mut hs = vec![];
    hyps.iter().for_each(|h| conjuncts(h, &mut hs));
    // keys of the first binder the statement excludes
    let mut except = vec![];
    for h in hs {
        if h.head() != Some("not") {
            continue;
        }
        let Some([_, eq]) = h.as_list() else { continue };
        let Some([op, x, y]) = eq.as_list() else { continue };
        if op.as_atom() != Some("=") {
            continue;
        }
        for (b, t) in [(x, y), (y, x)] {
            if b.as_atom() == Some(names[0]) && !mentions(t) {
                except.push(t.clone());
            }
        }
    }
    // the array of a select chain over the binders in order
    let chain = |s: &Sexp| -> Option<Sexp> {
        let mut cur = s;
        for n in names.iter().rev() {
            let items = cur.as_list()?;
            if items.len() != 3
                || items[0].as_atom() != Some("select")
                || items[2].as_atom() != Some(n)
            {
                return None;
            }
            cur = &items[1];
        }
        (!mentions(cur)).then(|| cur.clone())
    };
    // l and r equal but for one select chain each: their arrays
    fn diff(
        l: &Sexp,
        r: &Sexp,
        chain: &dyn Fn(&Sexp) -> Option<Sexp>,
    ) -> Option<Option<(Sexp, Sexp)>> {
        if l == r {
            return Some(None);
        }
        if let (Some(a), Some(b)) = (chain(l), chain(r)) {
            return Some(Some((a, b)));
        }
        let (Sexp::List(ls), Sexp::List(rs)) = (l, r) else { return None };
        if ls.len() != rs.len() {
            return None;
        }
        let mut found = None;
        for (x, y) in ls.iter().zip(rs) {
            if let Some(d) = diff(x, y, chain)? {
                if found.is_some() {
                    return None;
                }
                found = Some(d);
            }
        }
        Some(found)
    }
    let mut cs = vec![];
    conjuncts(concl, &mut cs);
    if cs.is_empty() {
        return None;
    }
    let mut out = vec![atom("and")];
    for c in cs {
        let Some([op, l, r]) = c.as_list() else { return None };
        if op.as_atom() != Some("=") {
            return None;
        }
        let (a, b) = diff(l, r, &chain)??;
        let mut rhs = b;
        for t in &except {
            rhs = Sexp::List(vec![
                atom("store"),
                rhs,
                t.clone(),
                Sexp::List(vec![atom("select"), a.clone(), t.clone()]),
            ]);
        }
        out.push(Sexp::List(vec![atom("="), a, rhs]));
    }
    Some(Sexp::List(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strengthens_frame_conditions() {
        let q = parse1(
            "(forall ((|a!1| Int)) (=> (and (<= 0 |a!1|) (<= |a!1| 9)) (=> (not (= |a!1| |t@1|)) (= (select |d@8| |a!1|) (select |d@4| |a!1|)))))",
        )
        .unwrap();
        let (b, body) = forall_parts(&q).unwrap();
        assert_eq!(
            frame_strengthening(&b, body).unwrap().to_string(),
            "(and (= |d@8| (store |d@4| |t@1| (select |d@8| |t@1|))))"
        );
        // accessors of nested arrays, two binders, no exception
        let q = parse1(
            "(forall ((|i!1| Int) (|u!2| Int)) (and (= (f (select (select |p@8| |i!1|) |u!2|)) (f (select (select |p@4| |i!1|) |u!2|))) (= (select |c@8| |i!1|) (select |c@4| |i!1|))))",
        );
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        // the second conjunct is not a chain over both binders
        assert!(frame_strengthening(&b, body).is_none());
        let q = parse1(
            "(forall ((|i!1| Int) (|u!2| Int)) (= (f (select (select |p@8| |i!1|) |u!2|)) (f (select (select |p@4| |i!1|) |u!2|))))",
        );
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert_eq!(frame_strengthening(&b, body).unwrap().to_string(), "(and (= |p@8| |p@4|))");
        // not a frame condition
        let q = parse1("(forall ((|a!1| Int)) (<= (select |d@8| |a!1|) (select |d@4| |a!1|)))");
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert!(frame_strengthening(&b, body).is_none());
    }

    #[test]
    fn grounds_at_reached_keys() {
        let mut defs = FxHashMap::default();
        defs.insert("|m@2|".to_string(), "(store |m@1| |k@3| 5)".to_string());
        let goal = parse1("(<= (select |m@2| |j@4|) 9)").unwrap();
        let idx = indices(&goal, &defs, 10_000);
        let fact =
            parse1("(forall ((|x!1| Int)) (=> (<= 0 |x!1|) (<= (select |m@1| |x!1|) 9)))").unwrap();
        let g = weaken(&fact, true, &idx).to_string();
        assert!(g.contains("(select |m@1| |j@4|)") && g.contains("(select |m@1| |k@3|)"), "{g}");
        assert!(!g.contains("forall"));
        // a quantifier under a negation in a fact is dropped, not grounded
        let neg = parse1("(not (forall ((|x!1| Int)) (= (select |m@1| |x!1|) 0)))").unwrap();
        assert_eq!(weaken(&neg, true, &idx).to_string(), "(not false)");
        // a lemma's axiom keeps its quantifier and triggers
        let ax = "(forall ((|x!1| Int)) (! (<= 0 (f |x!1|)) :pattern ((f |x!1|))))";
        assert_eq!(weaken(&parse1(ax).unwrap(), true, &idx).to_string(), ax);
    }

    #[test]
    fn caps_instances_before_overflow() {
        // 22 binders with 8 candidate keys each: 8^22 instances, past usize, are given up on.
        let names = (0..22).map(|i| format!("(x{i} Int)")).collect::<Vec<_>>().join(" ");
        let body =
            (0..22).map(|i| format!("(= (select |m@1| x{i}) 0)")).collect::<Vec<_>>().join(" ");
        let q = parse1(&format!("(forall ({names}) (and {body}))")).unwrap();
        let mut idx = Indices::default();
        idx.insert(("m".to_string(), 0), (0..8).map(|i| i.to_string()).collect());
        assert_eq!(weaken(&q, true, &idx).to_string(), "true");
        // Two binders, 8 keys each: 64 instances, within the cap.
        let q =
            parse1("(forall ((x0 Int) (x1 Int)) (= (select |m@1| x0) (select |m@1| x1)))").unwrap();
        assert!(!has_quant(&weaken(&q, true, &idx)));
    }

    #[test]
    fn skolemizes_goal_foralls() {
        let goal = parse1("(and (forall ((|x!1| Int)) (<= (select |m@1| |x!1|) 9)) true)").unwrap();
        let mut n = 0;
        let s = skolemize(&goal, &Indices::default(), &mut |_| {
            n += 1;
            format!("|sk@{n}|")
        })
        .unwrap();
        assert_eq!(s.to_string(), "(and (<= (select |m@1| |sk@1|) 9) true)");
    }
}
