//! Grounded queries: a quantifier-free weakening of a query, tried before the query itself.
//!
//! Under the quantified contract invariants a function assumes (forty to seventy of them in
//! Morpho Midnight), z3 spends its whole budget instantiating them and gives no answer, even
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
            f if items.len() == 2 && f != "not" && f != "-" => {
                let fld = f.trim_matches('|');
                let fam = match fam_level(items.get(1)?) {
                    Some((base, _)) => format!("{base}.{fld}"),
                    None => fld.to_string(),
                };
                Some((fam, 0))
            }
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
            let n: usize = cands.iter().map(Vec::len).product();
            if n == 0 || n > MAX_INSTANCES {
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

type ExclClause = Vec<(usize, Sexp)>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum ChainStep {
    Select(usize),
    Field(String),
}

fn select_chain(base: &Sexp, keys: &[Sexp]) -> Sexp {
    keys.iter().fold(base.clone(), |acc, k| Sexp::List(vec![atom("select"), acc, k.clone()]))
}

fn store_chain(base: Sexp, keys: &[Sexp], val: Sexp) -> Sexp {
    match keys.split_first() {
        None => val,
        Some((k, rest)) => {
            let inner = if rest.is_empty() {
                val
            } else {
                let sub = Sexp::List(vec![atom("select"), base.clone(), k.clone()]);
                store_chain(sub, rest, val)
            };
            Sexp::List(vec![atom("store"), base, k.clone(), inner])
        }
    }
}

/// Extracts an exclusion tuple `[(binder_idx, term), ...]` from a hypothesis clause:
/// - `(not (= b t))`
/// - `(or ...)` of such inequalities (possibly nested)
/// - `(not (and (= b t) ...))` (possibly nested)
fn parse_exclusion(
    h: &Sexp,
    names: &[&str],
    mentions: &dyn Fn(&Sexp) -> bool,
) -> Option<Vec<(usize, Sexp)>> {
    fn eq_pair(
        s: &Sexp,
        names: &[&str],
        mentions: &dyn Fn(&Sexp) -> bool,
    ) -> Option<(usize, Sexp)> {
        let [op, x, y] = s.as_list()? else { return None };
        if op.as_atom() != Some("=") {
            return None;
        }
        for (b, t) in [(x, y), (y, x)] {
            if let Some(a) = b.as_atom()
                && let Some(k) = names.iter().position(|n| *n == a)
                && !mentions(t)
            {
                return Some((k, t.clone()));
            }
        }
        None
    }
    fn collect_or<'s>(s: &'s Sexp, out: &mut Vec<&'s Sexp>) {
        if s.head() == Some("or") {
            s.as_list().unwrap()[1..].iter().for_each(|x| collect_or(x, out));
        } else {
            out.push(s);
        }
    }
    fn collect_and<'s>(s: &'s Sexp, out: &mut Vec<&'s Sexp>) {
        if s.head() == Some("and") {
            s.as_list().unwrap()[1..].iter().for_each(|x| collect_and(x, out));
        } else {
            out.push(s);
        }
    }
    let mut pairs = vec![];
    if let Some([op, inner]) = h.as_list()
        && op.as_atom() == Some("not")
        && inner.head() == Some("and")
    {
        let mut eqs = vec![];
        collect_and(inner, &mut eqs);
        for e in eqs {
            pairs.push(eq_pair(e, names, mentions)?);
        }
    } else {
        let mut disjs = vec![];
        collect_or(h, &mut disjs);
        for d in disjs {
            let [op, inner] = d.as_list()? else { return None };
            if op.as_atom() != Some("not") {
                return None;
            }
            pairs.push(eq_pair(inner, names, mentions)?);
        }
    }
    if pairs.is_empty() {
        return None;
    }
    // Deduplicate; conflicting terms for the same binder mean a tautological `or` (not a point).
    let mut out: Vec<(usize, Sexp)> = vec![];
    for (k, t) in pairs {
        if let Some((_, prev)) = out.iter().find(|(j, _)| *j == k) {
            if prev != &t {
                return None;
            }
        } else {
            out.push((k, t));
        }
    }
    Some(out)
}

/// Peels matching `select` (by binder) and unary field-accessor steps from `(l, r)` until both
/// bases are binder-free.
fn extract_chain(
    l: &Sexp,
    r: &Sexp,
    names: &[&str],
    mentions: &dyn Fn(&Sexp) -> bool,
) -> Option<(Sexp, Sexp, Vec<ChainStep>)> {
    let mut cl = l;
    let mut cr = r;
    let mut rev_steps = vec![];
    while mentions(cl) || mentions(cr) {
        let (Some(ls), Some(rs)) = (cl.as_list(), cr.as_list()) else { return None };
        if ls.len() == 3
            && rs.len() == 3
            && ls[0].as_atom() == Some("select")
            && rs[0].as_atom() == Some("select")
            && ls[2] == rs[2]
            && let Some(a) = ls[2].as_atom()
            && let Some(k) = names.iter().position(|n| *n == a)
        {
            rev_steps.push(ChainStep::Select(k));
            cl = &ls[1];
            cr = &rs[1];
        } else if ls.len() == 2
            && rs.len() == 2
            && ls[0] == rs[0]
            && let Some(f) = ls[0].as_atom()
            && f != "not"
            && f != "-"
        {
            rev_steps.push(ChainStep::Field(f.to_string()));
            cl = &ls[1];
            cr = &rs[1];
        } else {
            return None;
        }
    }
    if cl == cr {
        return None;
    }
    rev_steps.reverse();
    // Must select by at least one binder, with each binder used at most once.
    let mut seen_b = vec![];
    for s in &rev_steps {
        if let ChainStep::Select(k) = *s {
            if seen_b.contains(&k) {
                return None;
            }
            seen_b.push(k);
        }
    }
    if seen_b.is_empty() {
        return None;
    }
    Some((cl.clone(), cr.clone(), rev_steps))
}

fn strengthen_chain(
    mut a: Sexp,
    mut b: Sexp,
    steps: &[ChainStep],
    excl: &[ExclClause],
    idx: &Indices,
    out: &mut Vec<Sexp>,
) {
    let mut i = 0;
    while let Some(ChainStep::Field(f)) = steps.get(i) {
        a = Sexp::List(vec![atom(f), a]);
        b = Sexp::List(vec![atom(f), b]);
        i += 1;
    }
    let rest = &steps[i..];
    if rest.is_empty() {
        if !excl.iter().any(Vec::is_empty) {
            out.push(Sexp::List(vec![atom("="), a, b]));
        }
        return;
    }
    let mut sel_binders = vec![];
    let mut p = 0;
    while let Some(ChainStep::Select(k)) = rest.get(p) {
        sel_binders.push(*k);
        p += 1;
    }
    let after = &rest[p..];
    let remaining_binders: Vec<usize> = rest
        .iter()
        .filter_map(|s| match s {
            ChainStep::Select(k) => Some(*k),
            ChainStep::Field(_) => None,
        })
        .collect();

    // Group applicable exclusions by their prefix tuple over `sel_binders`.
    let mut prefixes: Vec<(Vec<Sexp>, Vec<ExclClause>)> = vec![];
    for cl in excl {
        // An exclusion that mentions a binder unused by this conjunct cannot exempt any key of it.
        if cl.iter().any(|(k, _)| !remaining_binders.contains(k)) {
            continue;
        }
        // Match a contiguous prefix of `sel_binders`.
        let mut pt = vec![];
        for &bk in &sel_binders {
            if let Some((_, t)) = cl.iter().find(|(k, _)| *k == bk) {
                pt.push(t.clone());
            } else {
                break;
            }
        }
        if pt.is_empty() {
            continue;
        }
        let suffix: Vec<(usize, Sexp)> =
            cl.iter().filter(|(k, _)| !sel_binders.contains(k)).cloned().collect();
        // A partial prefix exclusion only applies if it carries no deeper constraints.
        if pt.len() < sel_binders.len()
            && (!suffix.is_empty() || cl.iter().any(|(k, _)| sel_binders[pt.len()..].contains(k)))
        {
            continue;
        }
        if let Some((_, sufs)) = prefixes.iter_mut().find(|(prev, _)| *prev == pt) {
            if !sufs.contains(&suffix) {
                sufs.push(suffix);
            }
        } else {
            prefixes.push((pt, vec![suffix]));
        }
    }

    // When framing a struct field with no exclusions (e.g. `forall i :: a[i].f == old(a[i].f)`
    // while another field of `a[k]` changed), keep reached keys free in sibling fields while
    // still equating the framed field at those keys.
    if !after.is_empty()
        && prefixes.is_empty()
        && let Some((fam, base_lvl)) = fam_level(&a)
    {
        let per: Vec<Vec<String>> = (0..sel_binders.len())
            .map(|k| idx.get(&(fam.clone(), base_lvl + k)).cloned().unwrap_or_default())
            .collect();
        let prod: usize = per.iter().map(Vec::len).product();
        if prod > 0 && prod <= 8 {
            let mut pick = vec![0usize; per.len()];
            loop {
                let pt: Vec<Sexp> = per
                    .iter()
                    .zip(&pick)
                    .map(|(c, &j)| parse1(&c[j]).unwrap_or_else(|| atom(&c[j])))
                    .collect();
                prefixes.push((pt, vec![]));
                let mut k = 0;
                loop {
                    if k == pick.len() {
                        break;
                    }
                    pick[k] += 1;
                    if pick[k] < per[k].len() {
                        break;
                    }
                    pick[k] = 0;
                    k += 1;
                }
                if k == pick.len() {
                    break;
                }
            }
        }
    }

    let mut rhs = b.clone();
    for (pt, _) in &prefixes {
        let val = select_chain(&a, pt);
        rhs = store_chain(rhs, pt, val);
    }
    out.push(Sexp::List(vec![atom("="), a.clone(), rhs]));

    for (pt, suffix_excls) in prefixes {
        if pt.len() == sel_binders.len()
            && !after.is_empty()
            && !suffix_excls.iter().any(Vec::is_empty)
        {
            strengthen_chain(
                select_chain(&a, &pt),
                select_chain(&b, &pt),
                after,
                &suffix_excls,
                idx,
                out,
            );
        }
    }
}

/// A quantifier-free formula that implies the universal statement `binders`/`body` when it is
/// a frame condition: `forall a.. :: H ==> F(A[a]..) == F(B[a]..)` (conjunctions of such
/// equalities, A and B free of the binders, including nested mappings and struct-field chains).
/// Its strengthening equates the arrays except at the keys H excludes (using nested `store`s,
/// recursing into struct fields so sibling fields at excluded or reached keys stay free). A
/// model of a query with it in place of the statement satisfies the statement, which instances
/// never settle when a havocked array differs from the old one at fresh keys.
pub(crate) fn frame_strengthening(
    binders: &[(String, String)],
    body: &Sexp,
    idx: &Indices,
) -> Option<Sexp> {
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
    let mut except = vec![];
    let mut free_hyps = vec![];
    for h in hs {
        if !mentions(h) {
            free_hyps.push(h.clone());
        } else if let Some(ex) = parse_exclusion(h, &names, &mentions) {
            except.push(ex);
        }
    }
    // l and r equal but for one select/field chain each
    fn diff(
        l: &Sexp,
        r: &Sexp,
        names: &[&str],
        mentions: &dyn Fn(&Sexp) -> bool,
    ) -> Option<Option<(Sexp, Sexp, Vec<ChainStep>)>> {
        if l == r {
            return Some(None);
        }
        if let Some(ch) = extract_chain(l, r, names, mentions) {
            return Some(Some(ch));
        }
        let (Sexp::List(ls), Sexp::List(rs)) = (l, r) else { return None };
        if ls.len() != rs.len() {
            return None;
        }
        let mut found = None;
        for (x, y) in ls.iter().zip(rs) {
            if let Some(d) = diff(x, y, names, mentions)? {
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
        let (a, b, steps) = diff(l, r, &names, &mentions)??;
        strengthen_chain(a, b, &steps, &except, idx, &mut out);
    }
    let res = Sexp::List(out);
    if free_hyps.is_empty() {
        Some(res)
    } else {
        let guard = if free_hyps.len() == 1 {
            free_hyps.pop().unwrap()
        } else {
            let mut g = vec![atom("and")];
            g.extend(free_hyps);
            Sexp::List(g)
        };
        Some(Sexp::List(vec![atom("=>"), guard, res]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strengthens_frame_conditions() {
        let empty = Indices::default();
        let q = parse1(
            "(forall ((|a!1| Int)) (=> (and (<= 0 |a!1|) (<= |a!1| 9)) (=> (not (= |a!1| |t@1|)) (= (select |d@8| |a!1|) (select |d@4| |a!1|)))))",
        )
        .unwrap();
        let (b, body) = forall_parts(&q).unwrap();
        assert_eq!(
            frame_strengthening(&b, body, &empty).unwrap().to_string(),
            "(and (= |d@8| (store |d@4| |t@1| (select |d@8| |t@1|))))"
        );
        // accessors of nested arrays, two binders, second conjunct over a prefix of the binders
        let q = parse1(
            "(forall ((|i!1| Int) (|u!2| Int)) (and (= (f (select (select |p@8| |i!1|) |u!2|)) (f (select (select |p@4| |i!1|) |u!2|))) (= (select |c@8| |i!1|) (select |c@4| |i!1|))))",
        );
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert_eq!(
            frame_strengthening(&b, body, &empty).unwrap().to_string(),
            "(and (= |p@8| |p@4|) (= |c@8| |c@4|))"
        );
        // nested mapping of structs with a mapping field and tuple exclusion
        let q = parse1(
            "(forall ((|_s!1| Int) (|_c!2| Int) (|_o!3| Int)) (=> (or (or (not (= |_s!1| |s@1|)) (not (= |_c!2| |c@2|))) (not (= |_o!3| |o@3|))) (= (select (|M.bal| (select (select |md@9| |_s!1|) |_c!2|)) |_o!3|) (select (|M.bal| (select (select |md@1| |_s!1|) |_c!2|)) |_o!3|))))",
        );
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert_eq!(
            frame_strengthening(&b, body, &empty).unwrap().to_string(),
            "(and (= |md@9| (store |md@1| |s@1| (store (select |md@1| |s@1|) |c@2| (select (select |md@9| |s@1|) |c@2|)))) (= (|M.bal| (select (select |md@9| |s@1|) |c@2|)) (store (|M.bal| (select (select |md@1| |s@1|) |c@2|)) |o@3| (select (|M.bal| (select (select |md@9| |s@1|) |c@2|)) |o@3|))))"
        );
        // unchanged sibling field with reached key in idx keeps other fields at that key free
        let mut idx = Indices::default();
        idx.insert(("rows".to_string(), 0), vec!["|k@1|".to_string()]);
        let q = parse1(
            "(forall ((|i!1| Int)) (= (|R.eng| (select |rows@9| |i!1|)) (|R.eng| (select |rows@1| |i!1|))))",
        );
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert_eq!(
            frame_strengthening(&b, body, &idx).unwrap().to_string(),
            "(and (= |rows@9| (store |rows@1| |k@1| (select |rows@9| |k@1|))) (= (|R.eng| (select |rows@9| |k@1|)) (|R.eng| (select |rows@1| |k@1|))))"
        );
        // not a frame condition
        let q = parse1("(forall ((|a!1| Int)) (<= (select |d@8| |a!1|) (select |d@4| |a!1|)))");
        let (b, body) = forall_parts(q.as_ref().unwrap()).unwrap();
        assert!(frame_strengthening(&b, body, &empty).is_none());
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
