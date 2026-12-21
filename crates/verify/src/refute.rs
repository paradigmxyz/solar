//! Sound refutation of nonlinear SMT-LIB queries via exact arbitrary-precision evaluation,
//! constant propagation, QF_NRA real relaxation, and denominator-singularity root probing.
//!
//! **Soundness invariant:** [`refute`] returns `Some(cex)` **only** when a concrete integer and
//! boolean assignment evaluates **100%** of the active SMT-LIB assertions, the path guard, and
//! `(not goal)` to `true` under exact arbitrary-precision SMT-LIB arithmetic. Any assertion
//! containing unsupported constructs (quantifiers, uninterpreted functions, arrays, bitvectors)
//! that cannot be short-circuited away causes validation to reject the candidate, guaranteeing
//! zero false positives.
//!
//! When a nonlinear query is left undecided by Z3, [`refute`] runs four complementary stages:
//! 1. **Constant propagation & boundary seeds:** extracts dominating guard facts (intersecting
//!    across `or` branches), propagates fixed equalities through the SSA DAG, and checks the
//!    resulting assignment plus domain boundary seeds in milliseconds with no external solver.
//! 2. **Full-query QF_NRA relaxation:** translates `Int` to `Real`, signed/unsigned wrapping `mod`
//!    to no-wrap reals, and signed/unsigned `div` to real division, solves with Z3's `qfnra-nlsat`,
//!    rounds rational/decimal models with arbitrary precision, and searches local integer
//!    neighborhoods.
//! 3. **Denominator-singularity root probing:** collects every non-constant denominator `d`
//!    appearing in `div`/`mod`, slices `d`'s backward cone of influence together with compatible
//!    domain preconditions, solves `d = 0` in QF_NRA to locate poles analytically, refines each
//!    pole to the exact integer sign-change root via binary search, and probes fine and exponential
//!    integer neighborhoods around the pole.
//! 4. **Goal-cone QF_NRA probing:** slices `(not goal)`'s backward cone of influence together with
//!    domain preconditions for non-singularity nonlinear bugs buried inside large functions.

use crate::{
    operator::Operator,
    sexp::{self, Sexp},
};
use num_bigint::BigInt;
use num_traits::{One, Signed, Zero};
use solar_parse::interface::data_structures::map::{FxHashMap, FxHashSet};
use std::{
    io::Write,
    process::{Command, Stdio},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// A concrete SMT-LIB value in the exact evaluator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Val {
    Int(BigInt),
    Bool(bool),
}

impl Val {
    fn as_int(&self) -> Option<&BigInt> {
        match self {
            Self::Int(n) => Some(n),
            Self::Bool(_) => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int(_) => None,
        }
    }

    fn display(&self) -> String {
        match self {
            Self::Int(n) => n.to_string(),
            Self::Bool(b) => b.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Int,
    Bool,
    Other,
}

impl Sort {
    fn of(s: &Sexp) -> Self {
        match s.as_atom() {
            Some("Int") => Self::Int,
            Some("Bool") => Self::Bool,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug)]
struct DefineFun {
    params: Vec<String>,
    body: Sexp,
}

#[derive(Clone, Debug, Default)]
struct IntDomain {
    lo: Option<BigInt>,
    hi: Option<BigInt>,
    not_eq: Vec<BigInt>,
}

impl IntDomain {
    fn tighten_lo(&mut self, v: BigInt) {
        self.lo = Some(match self.lo.take() {
            Some(old) => old.max(v),
            None => v,
        });
    }

    fn tighten_hi(&mut self, v: BigInt) {
        self.hi = Some(match self.hi.take() {
            Some(old) => old.min(v),
            None => v,
        });
    }

    fn contains(&self, v: &BigInt) -> bool {
        if let Some(lo) = &self.lo
            && v < lo
        {
            return false;
        }
        if let Some(hi) = &self.hi
            && v > hi
        {
            return false;
        }
        !self.not_eq.contains(v)
    }

    fn clamp(&self, mut v: BigInt) -> BigInt {
        if let Some(lo) = &self.lo
            && v < *lo
        {
            v = lo.clone();
        }
        if let Some(hi) = &self.hi
            && v > *hi
        {
            v = hi.clone();
        }
        v
    }

    /// Picks a simple value inside this domain (preferring 0, then 1, then lower bound).
    fn default_val(&self) -> BigInt {
        let zero = BigInt::zero();
        if self.contains(&zero) {
            return zero;
        }
        let one = BigInt::one();
        if self.contains(&one) {
            return one;
        }
        let neg_one = BigInt::from(-1);
        if self.contains(&neg_one) {
            return neg_one;
        }
        if let Some(lo) = &self.lo {
            let mut c = lo.clone();
            for _ in 0..8 {
                if self.contains(&c) {
                    return c;
                }
                c += 1;
            }
            return lo.clone();
        }
        if let Some(hi) = &self.hi {
            let mut c = hi.clone();
            for _ in 0..8 {
                if self.contains(&c) {
                    return c;
                }
                c -= 1;
            }
            return hi.clone();
        }
        zero
    }
}

/// Active SMT-LIB query parsed from a transcript plus `(assert guard)` and `(assert (not goal))`.
struct Query {
    decls: Vec<(String, Sort)>,
    decl_sort: FxHashMap<String, Sort>,
    funs: FxHashMap<String, DefineFun>,
    asserts: Vec<Sexp>,
    defs: FxHashMap<String, Sexp>,
    def_order: Vec<String>,
    free_ints: Vec<String>,
    free_bools: Vec<String>,
    dom_facts: Vec<Sexp>,
    domains: FxHashMap<String, IntDomain>,
    const_env: FxHashMap<String, Val>,
    guard_idx: usize,
    neg_goal_idx: usize,
}

#[derive(Default)]
struct Frame {
    decls: Vec<(String, Sort)>,
    funs: Vec<(String, DefineFun)>,
    asserts: Vec<Sexp>,
}

/// Attempts to soundly refute `transcript` + `(assert guard)` + `(assert (not goal))`.
///
/// Returns `Some(cex_values)` **only** after verifying 100% of active assertions with exact
/// arbitrary-precision BigInt/Bool evaluation.
pub(crate) fn refute(
    transcript: &str,
    guard: &str,
    goal: &str,
    cex: &[(String, String)],
    timeout_ms: u64,
    cancel: &AtomicBool,
) -> Option<Vec<(String, String)>> {
    if cancel.load(Ordering::SeqCst) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(500, 15_000));
    let query = Query::parse(transcript, guard, goal)?;

    // Stage 1: Constant propagation & boundary seeds (milliseconds, no external solver).
    if let Some(env) = query.try_const_and_seeds(cancel) {
        return Some(query.extract_cex(&env, cex));
    }
    if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
        return None;
    }

    // Stage 2: Direct QF_NRA relaxation on the full query (fast for small/medium nonlinear VCs).
    let left_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
    if left_ms >= 300 {
        let full_budget =
            if query.def_order.len() > 60 { left_ms.min(600) } else { left_ms.min(1800) };
        if let Some(env) = query.try_full_nra(full_budget, cancel) {
            return Some(query.extract_cex(&env, cex));
        }
    }
    if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
        return None;
    }

    // Stage 3: Denominator-singularity / pole probing via cone-of-influence QF_NRA + exact
    // integer sign-change binary search & exponential neighborhood probing.
    if let Some(env) = query.try_denom_singularities(deadline, cancel) {
        return Some(query.extract_cex(&env, cex));
    }
    if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
        return None;
    }

    // Stage 4: Goal-cone QF_NRA probing (for non-singularity bugs inside large functions).
    let left_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
    if left_ms >= 300
        && let Some(env) = query.try_goal_cone_nra(left_ms.min(2000), cancel)
    {
        return Some(query.extract_cex(&env, cex));
    }

    None
}

impl Query {
    fn parse(transcript: &str, guard: &str, goal: &str) -> Option<Self> {
        let guard_sx = sexp::parse(guard).next()?.ok()?;
        let goal_sx = sexp::parse(goal).next()?.ok()?;
        let neg_goal_sx = Sexp::List(vec![Sexp::Atom("not".into()), goal_sx]);

        let mut frames = vec![Frame::default()];
        for item in sexp::parse(transcript) {
            let Ok(cmd) = item else { return None };
            let Some(items) = cmd.as_list() else { continue };
            let Some(head) = items.first().and_then(Sexp::as_atom) else { continue };
            match head {
                "push" => {
                    let n: usize = items
                        .get(1)
                        .and_then(Sexp::as_atom)
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(1);
                    for _ in 0..n.min(64) {
                        frames.push(Frame::default());
                    }
                }
                "pop" => {
                    let n: usize = items
                        .get(1)
                        .and_then(Sexp::as_atom)
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(1);
                    for _ in 0..n {
                        if frames.len() > 1 {
                            frames.pop();
                        }
                    }
                }
                "declare-const" => {
                    if let [_, Sexp::Atom(name), sort] = items {
                        frames.last_mut().unwrap().decls.push((name.clone(), Sort::of(sort)));
                    }
                }
                "declare-fun" => {
                    if let [_, Sexp::Atom(name), Sexp::List(params), ret] = items
                        && params.is_empty()
                    {
                        frames.last_mut().unwrap().decls.push((name.clone(), Sort::of(ret)));
                    }
                }
                "define-fun" => {
                    if let [_, Sexp::Atom(name), Sexp::List(params), _, body] = items {
                        let mut pnames = Vec::with_capacity(params.len());
                        let mut ok = true;
                        for p in params {
                            if let Some([Sexp::Atom(pn), _]) = p.as_list() {
                                pnames.push(pn.clone());
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            frames.last_mut().unwrap().funs.push((
                                name.clone(),
                                DefineFun { params: pnames, body: body.clone() },
                            ));
                        }
                    }
                }
                "assert" => {
                    if let [_, expr] = items {
                        frames.last_mut().unwrap().asserts.push(expr.clone());
                    }
                }
                _ => {}
            }
        }

        let mut decls = Vec::new();
        let mut decl_sort = FxHashMap::default();
        let mut funs = FxHashMap::default();
        let mut asserts = Vec::new();
        for f in frames {
            for (n, s) in f.decls {
                if decl_sort.insert(n.clone(), s).is_none() {
                    decls.push((n, s));
                }
            }
            for (n, df) in f.funs {
                funs.insert(n, df);
            }
            asserts.extend(f.asserts);
        }
        let guard_idx = asserts.len();
        asserts.push(guard_sx);
        let neg_goal_idx = asserts.len();
        asserts.push(neg_goal_sx);

        // Identify strictly acyclic SSA definitions `(= var rhs)` in topological order.
        let mut defs: FxHashMap<String, Sexp> = FxHashMap::default();
        let mut def_order: Vec<String> = Vec::new();
        let mut referenced_in_defs: FxHashSet<String> = FxHashSet::default();
        for a in &asserts {
            if let Some([Sexp::Atom(eq), Sexp::Atom(lhs), rhs]) = a.as_list()
                && eq == "="
                && matches!(decl_sort.get(lhs), Some(Sort::Int | Sort::Bool))
                && !defs.contains_key(lhs)
                && !referenced_in_defs.contains(lhs)
            {
                let mut syms = FxHashSet::default();
                collect_free_syms(rhs, &mut syms);
                if !syms.contains(lhs) {
                    referenced_in_defs.extend(syms);
                    defs.insert(lhs.clone(), rhs.clone());
                    def_order.push(lhs.clone());
                }
            }
        }

        // Collect all symbols that actually occur in active assertions.
        let mut used_syms = FxHashSet::default();
        for a in &asserts {
            collect_free_syms(a, &mut used_syms);
        }

        let mut free_ints = Vec::new();
        let mut free_bools = Vec::new();
        for (name, sort) in &decls {
            if defs.contains_key(name) || !used_syms.contains(name) {
                continue;
            }
            match sort {
                Sort::Int => free_ints.push(name.clone()),
                Sort::Bool => free_bools.push(name.clone()),
                Sort::Other => {}
            }
        }

        // Compute dominating facts from all top-level assertions (intersecting across `or`).
        let dom_facts = compute_dominator_facts(&asserts, &defs);

        // Extract simple per-variable domain bounds and constant assignments.
        let mut domains: FxHashMap<String, IntDomain> = FxHashMap::default();
        let mut const_env: FxHashMap<String, Val> = FxHashMap::default();

        for fact in &dom_facts {
            extract_domain_fact(fact, &decl_sort, &defs, &mut domains, &mut const_env);
        }
        for v in &free_ints {
            if let Some(d) = domains.get(v)
                && let (Some(lo), Some(hi)) = (&d.lo, &d.hi)
                && lo == hi
            {
                const_env.insert(v.clone(), Val::Int(lo.clone()));
            }
        }

        let mut q = Self {
            decls,
            decl_sort,
            funs,
            asserts,
            defs,
            def_order,
            free_ints,
            free_bools,
            dom_facts,
            domains,
            const_env,
            guard_idx,
            neg_goal_idx,
        };
        q.propagate_constants();
        Some(q)
    }

    /// Iteratively propagates known constants through SSA defs and dominating equalities.
    fn propagate_constants(&mut self) {
        let free_set: FxHashSet<&str> =
            self.free_ints.iter().chain(self.free_bools.iter()).map(String::as_str).collect();
        for _ in 0..8 {
            let before = self.const_env.len();
            for v in &self.def_order {
                if self.const_env.contains_key(v) {
                    continue;
                }
                if let Some(rhs) = self.defs.get(v)
                    && let Ok(val) = self.eval_expr(rhs, &self.const_env, &[], 0)
                {
                    self.const_env.insert(v.clone(), val);
                }
            }
            for fact in &self.dom_facts {
                if let Some([Sexp::Atom(eq), a, b]) = fact.as_list()
                    && eq == "="
                {
                    if let Some(name) = a.as_atom()
                        && free_set.contains(name)
                        && !self.const_env.contains_key(name)
                        && let Ok(val) = self.eval_expr(b, &self.const_env, &[], 0)
                    {
                        self.const_env.insert(name.to_string(), val);
                    } else if let Some(name) = b.as_atom()
                        && free_set.contains(name)
                        && !self.const_env.contains_key(name)
                        && let Ok(val) = self.eval_expr(a, &self.const_env, &[], 0)
                    {
                        self.const_env.insert(name.to_string(), val);
                    }
                }
            }
            if self.const_env.len() == before {
                break;
            }
        }
    }

    /// Evaluates a concrete candidate input assignment and returns the full validated environment
    /// **if and only if** EVERY active assertion in `self.asserts` evaluates to
    /// `Ok(Val::Bool(true))`.
    fn validate(&self, inputs: &FxHashMap<String, Val>) -> Option<FxHashMap<String, Val>> {
        let mut env = FxHashMap::default();
        env.reserve(self.decls.len());
        for v in &self.free_ints {
            let val =
                inputs.get(v).or_else(|| self.const_env.get(v)).cloned().unwrap_or_else(|| {
                    Val::Int(self.domains.get(v).map_or_else(BigInt::zero, IntDomain::default_val))
                });
            env.insert(v.clone(), val);
        }
        for v in &self.free_bools {
            let val = inputs
                .get(v)
                .or_else(|| self.const_env.get(v))
                .cloned()
                .unwrap_or(Val::Bool(false));
            env.insert(v.clone(), val);
        }
        for v in &self.def_order {
            if let Some(rhs) = self.defs.get(v)
                && let Ok(val) = self.eval_expr(rhs, &env, &[], 0)
            {
                env.insert(v.clone(), val);
            }
        }
        // Soundness gate: EVERY active assertion MUST evaluate to exact `true`.
        for a in &self.asserts {
            if self.eval_expr(a, &env, &[], 0) != Ok(Val::Bool(true)) {
                return None;
            }
        }
        Some(env)
    }

    /// Evaluates `cex` terms in a validated environment.
    fn extract_cex(
        &self,
        env: &FxHashMap<String, Val>,
        cex: &[(String, String)],
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (name, term) in cex {
            let Some(Ok(sx)) = sexp::parse(term).next() else { continue };
            if let Ok(val) = self.eval_expr(&sx, env, &[], 0) {
                out.push((name.clone(), val.display()));
            }
        }
        out
    }

    /// Stage 1: Check constant-propagated environment and simple domain boundary seeds.
    fn try_const_and_seeds(&self, cancel: &AtomicBool) -> Option<FxHashMap<String, Val>> {
        let empty = FxHashMap::default();
        if let Some(env) = self.validate(&empty) {
            return Some(env);
        }
        let free_unfixed: Vec<&String> =
            self.free_ints.iter().filter(|v| !self.const_env.contains_key(*v)).collect();
        if free_unfixed.is_empty() || cancel.load(Ordering::SeqCst) {
            return None;
        }
        let mut seed_maps: Vec<FxHashMap<String, Val>> = Vec::with_capacity(6);
        for mode in 0..6 {
            let mut m = FxHashMap::default();
            for v in &free_unfixed {
                let d = self.domains.get(*v);
                let val = match mode {
                    0 => d.and_then(|d| d.lo.clone()).unwrap_or_else(BigInt::zero),
                    1 => d.and_then(|d| d.hi.clone()).unwrap_or_else(BigInt::one),
                    2 => match d.and_then(|d| Some((d.lo.as_ref()?, d.hi.as_ref()?))) {
                        Some((lo, hi)) => (lo + hi) >> 1,
                        None => BigInt::one(),
                    },
                    3 => BigInt::zero(),
                    4 => BigInt::one(),
                    _ => BigInt::from(-1),
                };
                let val = d.map_or(val.clone(), |d| d.clamp(val));
                m.insert((*v).clone(), Val::Int(val));
            }
            seed_maps.push(m);
        }
        for m in &seed_maps {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(env) = self.validate(m) {
                return Some(env);
            }
        }
        None
    }

    /// Stage 2: Direct QF_NRA real relaxation of the full query.
    fn try_full_nra(&self, timeout_ms: u64, cancel: &AtomicBool) -> Option<FxHashMap<String, Val>> {
        let mut script = String::with_capacity(16 * 1024);
        script.push_str("(set-option :produce-models true)\n");
        script.push_str("(set-option :pp.decimal true)\n");
        script.push_str("(set-option :pp.decimal_precision 30)\n");

        let mut query_vars = Vec::new();
        for (name, sort) in &self.decls {
            match sort {
                Sort::Int => {
                    script.push_str(&format!("(declare-const {name} Real)\n"));
                    if !self.defs.contains_key(name) && self.free_ints.contains(name) {
                        query_vars.push((name.clone(), Sort::Int));
                    }
                }
                Sort::Bool => {
                    script.push_str(&format!("(declare-const {name} Bool)\n"));
                    if !self.defs.contains_key(name) && self.free_bools.contains(name) {
                        query_vars.push((name.clone(), Sort::Bool));
                    }
                }
                Sort::Other => {}
            }
        }
        for a in &self.asserts {
            if let Some(r) = relax_to_real(a, &self.decl_sort, true) {
                script.push_str(&format!("(assert {r})\n"));
            }
        }
        script.push_str("(check-sat-using (then simplify solve-eqs qfnra-nlsat))\n");
        if !query_vars.is_empty() {
            let names: Vec<&str> = query_vars.iter().map(|(n, _)| n.as_str()).collect();
            script.push_str(&format!("(get-value ({}))\n", names.join(" ")));
        }

        let model = run_z3_nra_model(&script, &query_vars, timeout_ms, cancel)?;
        let tunable: Vec<String> = self
            .free_ints
            .iter()
            .filter(|v| !self.const_env.contains_key(*v) && model.contains_key(*v))
            .cloned()
            .collect();
        self.search_around_model(&model, &tunable, None, cancel)
    }

    /// Stage 3: Denominator-singularity / pole probing.
    fn try_denom_singularities(
        &self,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Option<FxHashMap<String, Val>> {
        let denoms = self.collect_denominators();
        if denoms.is_empty() {
            return None;
        }
        let preconds = self.collect_light_preconds();

        let mut candidates: Vec<(usize, bool, Sexp, FxHashSet<String>)> = Vec::new();
        for d in denoms {
            let mut d_syms = FxHashSet::default();
            collect_free_syms(&d, &mut d_syms);
            let is_composite = d_syms.iter().any(|s| self.defs.contains_key(s));
            let Some(cone) = self.backward_cone(&d_syms, 80) else { continue };
            let has_tunable =
                self.free_ints.iter().any(|v| cone.contains(v) && !self.const_env.contains_key(v));
            if !has_tunable {
                continue;
            }
            candidates.push((cone.len(), !is_composite, d, cone));
        }
        candidates.sort_by_key(|(sz, is_bare, _, _)| (*is_bare, *sz));
        candidates.truncate(10);

        for (_, _, denom, d_cone) in candidates {
            if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                return None;
            }
            let d_inputs: Vec<String> =
                self.free_ints.iter().filter(|v| d_cone.contains(*v)).cloned().collect();
            let tunable: Vec<String> =
                d_inputs.iter().filter(|v| !self.const_env.contains_key(*v)).cloned().collect();
            if tunable.is_empty() {
                continue;
            }
            let d_str = denom.to_string();

            let mut need = d_cone.clone();
            let mut rel_preconds = Vec::new();
            for (p, p_cone) in &preconds {
                if p_cone.contains(&d_str) {
                    continue;
                }
                if d_inputs.iter().any(|v| p_cone.contains(v)) {
                    rel_preconds.push(p);
                    need.extend(p_cone.iter().cloned());
                }
            }
            let mut query_vars: Vec<(String, Sort)> = Vec::new();
            for v in &self.free_ints {
                if need.contains(v) {
                    query_vars.push((v.clone(), Sort::Int));
                }
            }
            for v in &self.free_bools {
                if need.contains(v) {
                    query_vars.push((v.clone(), Sort::Bool));
                }
            }

            let mut extra_constraints: Vec<String> = Vec::new();
            for attempt in 0..3 {
                let left_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                if cancel.load(Ordering::SeqCst) || left_ms < 250 {
                    return None;
                }
                let budget = left_ms.min(2000);
                let Some(model) = self.solve_slice_nra(
                    &need,
                    &rel_preconds,
                    &query_vars,
                    &denom,
                    &extra_constraints,
                    budget,
                    cancel,
                ) else {
                    if attempt == 0 && extra_constraints.is_empty() {
                        let left_ms =
                            deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                        if left_ms >= 300
                            && let Some(rd) = relax_to_real(&denom, &self.decl_sort, false)
                        {
                            let near = vec![format!("(and (>= {rd} (- 1000.0)) (<= {rd} 1000.0))")];
                            if let Some(m2) = self.solve_slice_nra_raw(
                                &need,
                                &rel_preconds,
                                &query_vars,
                                &near,
                                left_ms.min(1200),
                                cancel,
                            ) && let Some(env) = self.search_around_model(
                                &m2,
                                &tunable,
                                Some((&denom, &d_cone)),
                                cancel,
                            ) {
                                return Some(env);
                            }
                        }
                    }
                    break;
                };

                if let Some(env) =
                    self.search_around_model(&model, &tunable, Some((&denom, &d_cone)), cancel)
                {
                    return Some(env);
                }

                if let Some(div_c) = self.diversify_constraint(&model, &tunable, attempt) {
                    extra_constraints.push(div_c);
                } else {
                    break;
                }
            }
        }
        None
    }

    /// Stage 4: Goal-cone QF_NRA probing for non-singularity nonlinear bugs.
    fn try_goal_cone_nra(
        &self,
        timeout_ms: u64,
        cancel: &AtomicBool,
    ) -> Option<FxHashMap<String, Val>> {
        let neg_goal = &self.asserts[self.neg_goal_idx];
        let mut g_syms = FxHashSet::default();
        collect_free_syms(neg_goal, &mut g_syms);
        let g_cone = self.backward_cone(&g_syms, 90)?;
        let preconds = self.collect_light_preconds();

        let g_inputs: Vec<String> =
            self.free_ints.iter().filter(|v| g_cone.contains(*v)).cloned().collect();
        let tunable: Vec<String> =
            g_inputs.iter().filter(|v| !self.const_env.contains_key(*v)).cloned().collect();
        if tunable.is_empty() {
            return None;
        }
        let mut need = g_cone;
        let mut rel_preconds = Vec::new();
        for (p, p_cone) in &preconds {
            if g_inputs.iter().any(|v| p_cone.contains(v)) {
                rel_preconds.push(p);
                need.extend(p_cone.iter().cloned());
            }
        }
        let mut query_vars = Vec::new();
        for v in &self.free_ints {
            if need.contains(v) {
                query_vars.push((v.clone(), Sort::Int));
            }
        }
        for v in &self.free_bools {
            if need.contains(v) {
                query_vars.push((v.clone(), Sort::Bool));
            }
        }
        let ng_real = relax_to_real(neg_goal, &self.decl_sort, true)?;
        let extra = vec![ng_real.to_string()];
        let model = self.solve_slice_nra_raw(
            &need,
            &rel_preconds,
            &query_vars,
            &extra,
            timeout_ms,
            cancel,
        )?;
        self.search_around_model(&model, &tunable, None, cancel)
    }

    #[allow(clippy::too_many_arguments)]
    fn solve_slice_nra(
        &self,
        need: &FxHashSet<String>,
        rel_preconds: &[&Sexp],
        query_vars: &[(String, Sort)],
        denom: &Sexp,
        extra: &[String],
        timeout_ms: u64,
        cancel: &AtomicBool,
    ) -> Option<FxHashMap<String, RoundedVal>> {
        let rd = relax_to_real(denom, &self.decl_sort, false)?;
        let mut all_extra = Vec::with_capacity(extra.len() + 1);
        all_extra.push(format!("(= {rd} 0.0)"));
        all_extra.extend(extra.iter().cloned());
        self.solve_slice_nra_raw(need, rel_preconds, query_vars, &all_extra, timeout_ms, cancel)
    }

    fn solve_slice_nra_raw(
        &self,
        need: &FxHashSet<String>,
        rel_preconds: &[&Sexp],
        query_vars: &[(String, Sort)],
        extra_asserts: &[String],
        timeout_ms: u64,
        cancel: &AtomicBool,
    ) -> Option<FxHashMap<String, RoundedVal>> {
        let mut script = String::with_capacity(8 * 1024);
        script.push_str("(set-option :produce-models true)\n");
        script.push_str("(set-option :pp.decimal true)\n");
        script.push_str("(set-option :pp.decimal_precision 30)\n");

        for (name, sort) in &self.decls {
            if !need.contains(name) {
                continue;
            }
            match sort {
                Sort::Int => script.push_str(&format!("(declare-const {name} Real)\n")),
                Sort::Bool => script.push_str(&format!("(declare-const {name} Bool)\n")),
                Sort::Other => {}
            }
        }
        for v in &self.def_order {
            if !need.contains(v) {
                continue;
            }
            if let Some(rhs) = self.defs.get(v) {
                let eq =
                    Sexp::List(vec![Sexp::Atom("=".into()), Sexp::Atom(v.clone()), rhs.clone()]);
                if let Some(r) = relax_to_real(&eq, &self.decl_sort, false) {
                    script.push_str(&format!("(assert {r})\n"));
                }
            }
        }
        for p in rel_preconds {
            if let Some(r) = relax_to_real(p, &self.decl_sort, false) {
                script.push_str(&format!("(assert {r})\n"));
            }
        }
        for e in extra_asserts {
            script.push_str(&format!("(assert {e})\n"));
        }
        script.push_str("(check-sat-using (then simplify solve-eqs qfnra-nlsat))\n");
        if !query_vars.is_empty() {
            let names: Vec<&str> = query_vars.iter().map(|(n, _)| n.as_str()).collect();
            script.push_str(&format!("(get-value ({}))\n", names.join(" ")));
        }
        run_z3_nra_model(&script, query_vars, timeout_ms, cancel)
    }

    fn diversify_constraint(
        &self,
        model: &FxHashMap<String, RoundedVal>,
        tunable: &[String],
        attempt: usize,
    ) -> Option<String> {
        let v = tunable.get(attempt % tunable.len())?;
        let d = self.domains.get(v)?;
        let (lo, hi) = (d.lo.as_ref()?, d.hi.as_ref()?);
        if lo >= hi {
            return None;
        }
        let mid = (lo + hi) >> 1;
        let cur = match model.get(v) {
            Some(RoundedVal::Int(n, _)) => n,
            _ => return None,
        };
        if *cur <= mid {
            Some(format!("(>= {v} {mid}.0)"))
        } else {
            Some(format!("(<= {v} {mid}.0)"))
        }
    }

    /// Searches around a rounded QF_NRA model using exact BigInt evaluation:
    /// 1. Direct rounded point + fractional floor/ceil corners.
    /// 2. If `target_denom` is provided, exact integer sign-change binary search per tunable var
    ///    followed by fine + exponential neighborhood probing.
    /// 3. Fine + exponential neighborhood probing around the rounded model.
    fn search_around_model(
        &self,
        model: &FxHashMap<String, RoundedVal>,
        tunable: &[String],
        target_denom: Option<(&Sexp, &FxHashSet<String>)>,
        cancel: &AtomicBool,
    ) -> Option<FxHashMap<String, Val>> {
        let mut base: FxHashMap<String, Val> = FxHashMap::default();
        let mut alts: Vec<(String, BigInt)> = Vec::new();
        for (name, rv) in model {
            if self.const_env.contains_key(name) {
                continue;
            }
            match rv {
                RoundedVal::Int(primary, alt) => {
                    let clamped = self
                        .domains
                        .get(name)
                        .map_or_else(|| primary.clone(), |d| d.clamp(primary.clone()));
                    base.insert(name.clone(), Val::Int(clamped));
                    if let Some(a) = alt {
                        let ac = self
                            .domains
                            .get(name)
                            .map_or_else(|| a.clone(), |d| d.clamp(a.clone()));
                        alts.push((name.clone(), ac));
                    }
                }
                RoundedVal::Bool(b) => {
                    base.insert(name.clone(), Val::Bool(*b));
                }
            }
        }

        if let Some(env) = self.validate(&base) {
            return Some(env);
        }

        let corner_vars = alts.len().min(4);
        for mask in 1usize..(1usize << corner_vars) {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            let mut cand = base.clone();
            for (bit, (name, alt_val)) in alts.iter().take(corner_vars).enumerate() {
                if (mask & (1 << bit)) != 0 {
                    cand.insert(name.clone(), Val::Int(alt_val.clone()));
                }
            }
            if let Some(env) = self.validate(&cand) {
                return Some(env);
            }
        }

        for v in tunable {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            let Some(Val::Int(orig)) = base.get(v).cloned() else { continue };
            let mut centers = vec![orig.clone()];
            if let Some((denom, d_cone)) = target_denom
                && let Some(root) = self.find_integer_root(&base, v, &orig, denom, d_cone, cancel)
                && root != orig
            {
                centers.push(root);
            }
            let dom = self.domains.get(v);
            let mut cand = base.clone();
            let mut evals = 0usize;

            for center in centers {
                for delta in -12i64..=12i64 {
                    let x = &center + delta;
                    if dom.is_some_and(|d| !d.contains(&x)) {
                        continue;
                    }
                    cand.insert(v.clone(), Val::Int(x));
                    if let Some(env) = self.validate(&cand) {
                        return Some(env);
                    }
                }
                for k in 0u32..85 {
                    let step = BigInt::one() << k;
                    for &mult in &[1i64, -1, 3, -3, 5, -5, 7, -7] {
                        evals += 1;
                        if evals.is_multiple_of(64) && cancel.load(Ordering::SeqCst) {
                            return None;
                        }
                        let x = &center + &step * mult;
                        if dom.is_some_and(|d| !d.contains(&x)) {
                            continue;
                        }
                        cand.insert(v.clone(), Val::Int(x));
                        if let Some(env) = self.validate(&cand) {
                            return Some(env);
                        }
                    }
                }
            }
        }
        None
    }

    /// Locates the exact integer sign-change root of `denom` along free variable `var` starting
    /// near `start`, using exponential bracketing + binary search on the exact BigInt evaluator.
    fn find_integer_root(
        &self,
        base: &FxHashMap<String, Val>,
        var: &str,
        start: &BigInt,
        denom: &Sexp,
        d_cone: &FxHashSet<String>,
        cancel: &AtomicBool,
    ) -> Option<BigInt> {
        let cone_defs: Vec<&String> =
            self.def_order.iter().filter(|d| d_cone.contains(*d)).collect();
        let eval_d = |x: &BigInt| -> Option<BigInt> {
            let mut env = FxHashMap::default();
            for v in &self.free_ints {
                if !d_cone.contains(v) {
                    continue;
                }
                let val = if v == var {
                    Val::Int(x.clone())
                } else {
                    base.get(v).or_else(|| self.const_env.get(v)).cloned().unwrap_or_else(|| {
                        Val::Int(
                            self.domains.get(v).map_or_else(BigInt::zero, IntDomain::default_val),
                        )
                    })
                };
                env.insert(v.clone(), val);
            }
            for v in &self.free_bools {
                if !d_cone.contains(v) {
                    continue;
                }
                let val = base
                    .get(v)
                    .or_else(|| self.const_env.get(v))
                    .cloned()
                    .unwrap_or(Val::Bool(false));
                env.insert(v.clone(), val);
            }
            for &d in &cone_defs {
                if let Some(rhs) = self.defs.get(d)
                    && let Ok(val) = self.eval_expr(rhs, &env, &[], 0)
                {
                    env.insert(d.clone(), val);
                }
            }
            self.eval_expr(denom, &env, &[], 0).ok()?.as_int().cloned()
        };

        let d0 = eval_d(start)?;
        if d0.is_zero() {
            return Some(start.clone());
        }
        let dom = self.domains.get(var);
        let s0 = d0.sign();

        let mut bracket: Option<(BigInt, BigInt)> = None;
        for k in 0u32..75 {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            let step = BigInt::one() << k;
            for dir in [1i64, -1] {
                let x = start + &step * dir;
                let x = dom.map_or(x.clone(), |d| d.clamp(x));
                if x == *start {
                    continue;
                }
                if let Some(dx) = eval_d(&x) {
                    if dx.is_zero() {
                        return Some(x);
                    }
                    if dx.sign() != s0 {
                        bracket =
                            Some(if *start < x { (start.clone(), x) } else { (x, start.clone()) });
                        break;
                    }
                }
            }
            if bracket.is_some() {
                break;
            }
        }
        let (mut lo, mut hi) = bracket?;
        let slo = eval_d(&lo)?.sign();
        for _ in 0..90 {
            if &hi - &lo <= BigInt::one() {
                break;
            }
            let mid = (&lo + &hi) >> 1;
            let Some(dm) = eval_d(&mid) else { break };
            if dm.is_zero() {
                return Some(mid);
            }
            if dm.sign() == slo {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        match (eval_d(&lo), eval_d(&hi)) {
            (Some(dl), Some(dh)) if dh.abs() < dl.abs() => Some(hi),
            _ => Some(lo),
        }
    }

    /// Collects all unique non-constant denominator expressions appearing in `div` or `mod`.
    fn collect_denominators(&self) -> Vec<Sexp> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        for a in &self.asserts {
            collect_denoms_in(a, &mut seen, &mut out);
        }
        out
    }

    /// Collects top-level non-def assertions and dominating guard facts with small cones of
    /// influence, suitable as domain preconditions for slice QF_NRA queries.
    fn collect_light_preconds(&self) -> Vec<(Sexp, FxHashSet<String>)> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        let mut push_if_light = |e: &Sexp, max_defs: usize| {
            if !seen.insert(e.clone()) {
                return;
            }
            let mut syms = FxHashSet::default();
            collect_free_syms(e, &mut syms);
            if let Some(cone) = self.backward_cone(&syms, max_defs) {
                out.push((e.clone(), cone));
            }
        };

        for (i, a) in self.asserts.iter().enumerate() {
            if i == self.guard_idx || i == self.neg_goal_idx {
                continue;
            }
            if let Some([Sexp::Atom(eq), Sexp::Atom(lhs), _]) = a.as_list()
                && eq == "="
                && self.defs.contains_key(lhs)
            {
                continue;
            }
            push_if_light(a, 12);
        }
        for fact in &self.dom_facts {
            push_if_light(fact, 8);
        }
        out
    }

    /// Backward transitive closure of SSA definitions starting from `roots`, returning `None` if
    /// the number of expanded definitions exceeds `max_defs`.
    fn backward_cone(
        &self,
        roots: &FxHashSet<String>,
        max_defs: usize,
    ) -> Option<FxHashSet<String>> {
        let mut cone = FxHashSet::default();
        let mut stack: Vec<String> = roots.iter().cloned().collect();
        let mut expanded_defs = 0usize;
        while let Some(v) = stack.pop() {
            if !cone.insert(v.clone()) {
                continue;
            }
            if let Some(rhs) = self.defs.get(&v) {
                expanded_defs += 1;
                if expanded_defs > max_defs {
                    return None;
                }
                let mut syms = FxHashSet::default();
                collect_free_syms(rhs, &mut syms);
                stack.extend(syms);
            }
        }
        Some(cone)
    }

    /// Exact arbitrary-precision SMT-LIB evaluator for `Int` and `Bool` expressions.
    fn eval_expr(
        &self,
        expr: &Sexp,
        env: &FxHashMap<String, Val>,
        locals: &[(&str, Val)],
        depth: usize,
    ) -> Result<Val, ()> {
        if depth > 128 {
            return Err(());
        }
        match expr {
            Sexp::Atom(a) => {
                if a == "true" {
                    return Ok(Val::Bool(true));
                }
                if a == "false" {
                    return Ok(Val::Bool(false));
                }
                for (name, val) in locals.iter().rev() {
                    if *name == a {
                        return Ok(val.clone());
                    }
                }
                if let Some(val) = env.get(a) {
                    return Ok(val.clone());
                }
                if let Some(df) = self.funs.get(a)
                    && df.params.is_empty()
                {
                    return self.eval_expr(&df.body, env, locals, depth + 1);
                }
                if !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()) {
                    return BigInt::parse_bytes(a.as_bytes(), 10).map(Val::Int).ok_or(());
                }
                Err(())
            }
            Sexp::List(items) => {
                let (head, args) = items.split_first().ok_or(())?;
                let h = head.as_atom().ok_or(())?;
                if h == "let" {
                    let [Sexp::List(bindings), body] = args else { return Err(()) };
                    let mut bound: Vec<(&str, Val)> =
                        Vec::with_capacity(locals.len() + bindings.len());
                    bound.extend(locals.iter().cloned());
                    let mut new_vals = Vec::with_capacity(bindings.len());
                    for b in bindings {
                        let Some([Sexp::Atom(name), rhs]) = b.as_list() else { return Err(()) };
                        let val = self.eval_expr(rhs, env, locals, depth + 1)?;
                        new_vals.push((name.as_str(), val));
                    }
                    bound.extend(new_vals);
                    return self.eval_expr(body, env, &bound, depth + 1);
                }

                if let Some(op) = Operator::of(h) {
                    return self.eval_op(op, args, env, locals, depth);
                }

                if let Some(df) = self.funs.get(h)
                    && df.params.len() == args.len()
                {
                    let mut bound: Vec<(&str, Val)> = Vec::with_capacity(df.params.len());
                    for (p, a) in df.params.iter().zip(args) {
                        let val = self.eval_expr(a, env, locals, depth + 1)?;
                        bound.push((p.as_str(), val));
                    }
                    return self.eval_expr(&df.body, env, &bound, depth + 1);
                }

                Err(())
            }
        }
    }

    fn eval_op(
        &self,
        op: Operator,
        args: &[Sexp],
        env: &FxHashMap<String, Val>,
        locals: &[(&str, Val)],
        depth: usize,
    ) -> Result<Val, ()> {
        let eval_int = |e: &Sexp| -> Result<BigInt, ()> {
            self.eval_expr(e, env, locals, depth + 1)?.as_int().cloned().ok_or(())
        };
        let eval_bool = |e: &Sexp| -> Result<bool, ()> {
            self.eval_expr(e, env, locals, depth + 1)?.as_bool().ok_or(())
        };

        match op {
            Operator::Add => {
                if args.is_empty() {
                    return Err(());
                }
                let mut sum = BigInt::zero();
                for a in args {
                    sum += eval_int(a)?;
                }
                Ok(Val::Int(sum))
            }
            Operator::Sub => match args {
                [a] => Ok(Val::Int(-eval_int(a)?)),
                [first, rest @ ..] if !rest.is_empty() => {
                    let mut acc = eval_int(first)?;
                    for r in rest {
                        acc -= eval_int(r)?;
                    }
                    Ok(Val::Int(acc))
                }
                _ => Err(()),
            },
            Operator::Mul => {
                if args.is_empty() {
                    return Err(());
                }
                let mut prod = BigInt::one();
                for a in args {
                    prod *= eval_int(a)?;
                }
                Ok(Val::Int(prod))
            }
            Operator::Div => {
                let [a, b] = args else { return Err(()) };
                Ok(Val::Int(smt_div_mod(&eval_int(a)?, &eval_int(b)?).0))
            }
            Operator::Mod => {
                let [a, b] = args else { return Err(()) };
                Ok(Val::Int(smt_div_mod(&eval_int(a)?, &eval_int(b)?).1))
            }
            Operator::Abs => {
                let [a] = args else { return Err(()) };
                Ok(Val::Int(eval_int(a)?.abs()))
            }
            Operator::Lt | Operator::Le | Operator::Gt | Operator::Ge => {
                if args.len() < 2 {
                    return Err(());
                }
                let mut prev = eval_int(&args[0])?;
                for a in &args[1..] {
                    let cur = eval_int(a)?;
                    let ok = match op {
                        Operator::Lt => prev < cur,
                        Operator::Le => prev <= cur,
                        Operator::Gt => prev > cur,
                        Operator::Ge => prev >= cur,
                        _ => unreachable!(),
                    };
                    if !ok {
                        return Ok(Val::Bool(false));
                    }
                    prev = cur;
                }
                Ok(Val::Bool(true))
            }
            Operator::Eq => {
                if args.len() < 2 {
                    return Err(());
                }
                let first = self.eval_expr(&args[0], env, locals, depth + 1)?;
                for a in &args[1..] {
                    let cur = self.eval_expr(a, env, locals, depth + 1)?;
                    if first != cur {
                        return Ok(Val::Bool(false));
                    }
                }
                Ok(Val::Bool(true))
            }
            Operator::Distinct => {
                if args.len() < 2 {
                    return Err(());
                }
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    let cur = self.eval_expr(a, env, locals, depth + 1)?;
                    if vals.contains(&cur) {
                        return Ok(Val::Bool(false));
                    }
                    vals.push(cur);
                }
                Ok(Val::Bool(true))
            }
            Operator::And => {
                let mut saw_err = false;
                for a in args {
                    match eval_bool(a) {
                        Ok(false) => return Ok(Val::Bool(false)),
                        Ok(true) => {}
                        Err(()) => saw_err = true,
                    }
                }
                if saw_err { Err(()) } else { Ok(Val::Bool(true)) }
            }
            Operator::Or => {
                let mut saw_err = false;
                for a in args {
                    match eval_bool(a) {
                        Ok(true) => return Ok(Val::Bool(true)),
                        Ok(false) => {}
                        Err(()) => saw_err = true,
                    }
                }
                if saw_err { Err(()) } else { Ok(Val::Bool(false)) }
            }
            Operator::Not => {
                let [a] = args else { return Err(()) };
                Ok(Val::Bool(!eval_bool(a)?))
            }
            Operator::Implies => {
                if args.len() < 2 {
                    return Err(());
                }
                let mut saw_err = false;
                for a in &args[..args.len() - 1] {
                    match eval_bool(a) {
                        Ok(false) => return Ok(Val::Bool(true)),
                        Ok(true) => {}
                        Err(()) => saw_err = true,
                    }
                }
                match eval_bool(&args[args.len() - 1]) {
                    Ok(true) => Ok(Val::Bool(true)),
                    Ok(false) if !saw_err => Ok(Val::Bool(false)),
                    _ => Err(()),
                }
            }
            Operator::Xor => {
                if args.len() < 2 {
                    return Err(());
                }
                let mut acc = false;
                for a in args {
                    acc ^= eval_bool(a)?;
                }
                Ok(Val::Bool(acc))
            }
            Operator::Ite => {
                let [cond, then_e, else_e] = args else { return Err(()) };
                if eval_bool(cond)? {
                    self.eval_expr(then_e, env, locals, depth + 1)
                } else {
                    self.eval_expr(else_e, env, locals, depth + 1)
                }
            }
            Operator::Annotated => {
                let Some(inner) = args.first() else { return Err(()) };
                self.eval_expr(inner, env, locals, depth + 1)
            }
            Operator::Pow2 => {
                let Some(df) = self.funs.get("|pow2|") else { return Err(()) };
                if df.params.len() != args.len() {
                    return Err(());
                }
                let mut bound = Vec::with_capacity(df.params.len());
                for (p, a) in df.params.iter().zip(args) {
                    bound.push((p.as_str(), self.eval_expr(a, env, locals, depth + 1)?));
                }
                self.eval_expr(&df.body, env, &bound, depth + 1)
            }
            _ => Err(()),
        }
    }
}

/// SMT-LIB 2 Euclidean division and remainder: `a = b * q + r` with `0 <= r < |b|` for `b != 0`.
/// For `b == 0`, chooses the consistent total interpretation `(0, 0)` permitted by SMT-LIB `Ints`.
pub(crate) fn smt_div_mod(a: &BigInt, b: &BigInt) -> (BigInt, BigInt) {
    if b.is_zero() {
        return (BigInt::zero(), BigInt::zero());
    }
    let mut q = a / b;
    let mut r = a - b * &q;
    if r.is_negative() {
        if b.is_positive() {
            q -= 1;
            r += b;
        } else {
            q += 1;
            r -= b;
        }
    }
    (q, r)
}

/// Computes dominating atomic facts implied by top-level assertions (expanding SSA `Bool` defs,
/// unioning across `and`, and intersecting across `or`).
fn compute_dominator_facts(asserts: &[Sexp], defs: &FxHashMap<String, Sexp>) -> Vec<Sexp> {
    let mut memo: FxHashMap<Sexp, Rc<FxHashSet<Sexp>>> = FxHashMap::default();
    let mut budget = 300_000usize;

    fn implied(
        e: &Sexp,
        defs: &FxHashMap<String, Sexp>,
        memo: &mut FxHashMap<Sexp, Rc<FxHashSet<Sexp>>>,
        budget: &mut usize,
    ) -> Rc<FxHashSet<Sexp>> {
        if let Some(hit) = memo.get(e) {
            return Rc::clone(hit);
        }
        if *budget == 0 {
            let mut s = FxHashSet::default();
            s.insert(e.clone());
            return Rc::new(s);
        }
        let res = match e {
            Sexp::Atom(a) if a == "true" => Rc::new(FxHashSet::default()),
            Sexp::Atom(a) => {
                if let Some(rhs) = defs.get(a) {
                    let sub = implied(rhs, defs, memo, budget);
                    if sub.contains(e) {
                        sub
                    } else {
                        let mut out = (*sub).clone();
                        *budget = budget.saturating_sub(out.len() + 1);
                        out.insert(e.clone());
                        Rc::new(out)
                    }
                } else {
                    let mut s = FxHashSet::default();
                    s.insert(e.clone());
                    Rc::new(s)
                }
            }
            Sexp::List(items) => match items.first().and_then(Sexp::as_atom) {
                Some("and") => {
                    let mut out = FxHashSet::default();
                    for child in &items[1..] {
                        let sub = implied(child, defs, memo, budget);
                        if out.is_empty() {
                            out = (*sub).clone();
                        } else {
                            out.extend(sub.iter().cloned());
                        }
                        *budget = budget.saturating_sub(sub.len());
                    }
                    Rc::new(out)
                }
                Some("or") if items.len() > 1 => {
                    let mut iter = items[1..].iter();
                    let first = implied(iter.next().unwrap(), defs, memo, budget);
                    let mut out = (*first).clone();
                    for child in iter {
                        if out.is_empty() {
                            break;
                        }
                        let sub = implied(child, defs, memo, budget);
                        out.retain(|x| sub.contains(x));
                        *budget = budget.saturating_sub(out.len() + 1);
                    }
                    Rc::new(out)
                }
                _ => {
                    let mut s = FxHashSet::default();
                    s.insert(e.clone());
                    Rc::new(s)
                }
            },
        };
        memo.insert(e.clone(), Rc::clone(&res));
        res
    }

    let mut all = FxHashSet::default();
    let mut ordered = Vec::new();
    for a in asserts {
        if let Some([Sexp::Atom(eq), Sexp::Atom(lhs), _]) = a.as_list()
            && eq == "="
            && defs.contains_key(lhs)
        {
            continue;
        }
        let facts = implied(a, defs, &mut memo, &mut budget);
        for f in facts.iter() {
            if let Some(atom) = f.as_atom()
                && defs.contains_key(atom)
            {
                continue;
            }
            if all.insert(f.clone()) {
                ordered.push(f.clone());
            }
        }
    }
    ordered
}

fn parse_const_int(e: &Sexp) -> Option<BigInt> {
    match e {
        Sexp::Atom(a) if !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()) => {
            BigInt::parse_bytes(a.as_bytes(), 10)
        }
        Sexp::List(items) => match items.as_slice() {
            [Sexp::Atom(op), x] if op == "-" => Some(-parse_const_int(x)?),
            _ => None,
        },
        _ => None,
    }
}

fn extract_domain_fact(
    fact: &Sexp,
    decl_sort: &FxHashMap<String, Sort>,
    defs: &FxHashMap<String, Sexp>,
    domains: &mut FxHashMap<String, IntDomain>,
    const_env: &mut FxHashMap<String, Val>,
) {
    let is_free_int = |s: &str| decl_sort.get(s) == Some(&Sort::Int) && !defs.contains_key(s);
    let is_free_bool = |s: &str| decl_sort.get(s) == Some(&Sort::Bool) && !defs.contains_key(s);

    if let Sexp::Atom(a) = fact
        && is_free_bool(a)
    {
        const_env.insert(a.clone(), Val::Bool(true));
        return;
    }
    let Some(items) = fact.as_list() else { return };
    match items {
        [Sexp::Atom(op), Sexp::Atom(a)] if op == "not" && is_free_bool(a) => {
            const_env.insert(a.clone(), Val::Bool(false));
        }
        [Sexp::Atom(op), inner] if op == "not" => {
            if let Some([Sexp::Atom(eq), a, b]) = inner.as_list()
                && eq == "="
            {
                if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().not_eq.push(c);
                } else if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().not_eq.push(c);
                }
            }
        }
        [Sexp::Atom(op), a, b] => match op.as_str() {
            "=" => {
                if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    let d = domains.entry(v.to_string()).or_default();
                    d.tighten_lo(c.clone());
                    d.tighten_hi(c.clone());
                    const_env.insert(v.to_string(), Val::Int(c));
                } else if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    let d = domains.entry(v.to_string()).or_default();
                    d.tighten_lo(c.clone());
                    d.tighten_hi(c.clone());
                    const_env.insert(v.to_string(), Val::Int(c));
                }
            }
            "<=" => {
                if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_lo(c);
                } else if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_hi(c);
                }
            }
            "<" => {
                if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_lo(c + 1);
                } else if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_hi(c - 1);
                }
            }
            ">=" => {
                if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_lo(c);
                } else if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_hi(c);
                }
            }
            ">" => {
                if let (Some(v), Some(c)) = (a.as_atom(), parse_const_int(b))
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_lo(c + 1);
                } else if let (Some(c), Some(v)) = (parse_const_int(a), b.as_atom())
                    && is_free_int(v)
                {
                    domains.entry(v.to_string()).or_default().tighten_hi(c - 1);
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn collect_free_syms(expr: &Sexp, out: &mut FxHashSet<String>) {
    match expr {
        Sexp::Atom(a) => {
            if a != "true" && a != "false" && !a.bytes().all(|b| b.is_ascii_digit()) {
                out.insert(a.clone());
            }
        }
        Sexp::List(items) => {
            if let Some(head) = items.first().and_then(Sexp::as_atom) {
                if head == "let"
                    && let [_, Sexp::List(bindings), body] = items.as_slice()
                {
                    let mut bound = FxHashSet::default();
                    for b in bindings {
                        if let Some([Sexp::Atom(n), rhs]) = b.as_list() {
                            collect_free_syms(rhs, out);
                            bound.insert(n.as_str());
                        }
                    }
                    let mut body_syms = FxHashSet::default();
                    collect_free_syms(body, &mut body_syms);
                    for s in body_syms {
                        if !bound.contains(s.as_str()) {
                            out.insert(s);
                        }
                    }
                    return;
                }
                if matches!(head, "forall" | "exists") {
                    return;
                }
                for item in &items[1..] {
                    collect_free_syms(item, out);
                }
            }
        }
    }
}

fn collect_denoms_in(expr: &Sexp, seen: &mut FxHashSet<Sexp>, out: &mut Vec<Sexp>) {
    let Some(items) = expr.as_list() else { return };
    if let [Sexp::Atom(op), _, denom] = items
        && matches!(op.as_str(), "div" | "mod")
    {
        let d = match denom.as_list() {
            Some([Sexp::Atom(abs), inner]) if abs == "abs" => inner,
            _ => denom,
        };
        if parse_const_int(d).is_none() && seen.insert(d.clone()) {
            out.push(d.clone());
        }
    }
    for item in items.iter().skip(1) {
        collect_denoms_in(item, seen, out);
    }
}

/// Relaxes an Int/Bool SMT-LIB expression into a QF_NRA Real/Bool expression.
/// Returns `None` if the expression uses unsupported constructs (quantifiers, arrays, bitvectors,
/// uninterpreted functions).
fn relax_to_real(
    expr: &Sexp,
    decl_sort: &FxHashMap<String, Sort>,
    tighten_nonzero: bool,
) -> Option<Sexp> {
    match expr {
        Sexp::Atom(a) => {
            if a == "true" || a == "false" {
                return Some(expr.clone());
            }
            if !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()) {
                return Some(Sexp::Atom(format!("{a}.0")));
            }
            match decl_sort.get(a) {
                Some(Sort::Int | Sort::Bool) => Some(expr.clone()),
                _ => None,
            }
        }
        Sexp::List(items) => {
            let (head, args) = items.split_first()?;
            let h = head.as_atom()?;

            // Pattern 1: signed wrapping `(- (mod (+ x H) M) H)` where M == 2*H -> relax(x)
            if h == "-"
                && let [mod_expr, h_expr] = args
                && let Some([Sexp::Atom(m_op), inner, m_expr]) = mod_expr.as_list()
                && m_op == "mod"
                && let (Some(m_val), Some(h_val)) =
                    (parse_const_int(m_expr), parse_const_int(h_expr))
                && m_val == &h_val * 2
                && let Some([Sexp::Atom(p_op), x_expr, h2_expr]) = inner.as_list()
                && p_op == "+"
                && h2_expr == h_expr
            {
                return relax_to_real(x_expr, decl_sort, tighten_nonzero);
            }

            // Pattern 2: signed truncating division encoding -> `(/ relax(n) relax(d))`
            if h == "*"
                && let [lhs, rhs] = args
                && let Some([Sexp::Atom(i1), c1, _, _]) = lhs.as_list()
                && let Some([Sexp::Atom(i2), _, t2, _]) = rhs.as_list()
                && i1 == "ite"
                && i2 == "ite"
                && let Some([Sexp::Atom(lt), d_expr, Sexp::Atom(z)]) = c1.as_list()
                && lt == "<"
                && z == "0"
                && let Some([Sexp::Atom(div_op), n_expr, abs_d]) = t2.as_list()
                && div_op == "div"
                && let Some([Sexp::Atom(abs_op), d2_expr]) = abs_d.as_list()
                && abs_op == "abs"
                && d2_expr == d_expr
            {
                let rn = relax_to_real(n_expr, decl_sort, tighten_nonzero)?;
                let rd = relax_to_real(d_expr, decl_sort, tighten_nonzero)?;
                return Some(Sexp::List(vec![Sexp::Atom("/".into()), rn, rd]));
            }

            // Pattern 3: integer non-zero `(not (= x 0))` -> `(or (>= x 1.0) (<= x (- 1.0)))`
            if tighten_nonzero
                && h == "not"
                && let [inner] = args
                && let Some([Sexp::Atom(eq), x_expr, Sexp::Atom(z)]) = inner.as_list()
                && eq == "="
                && z == "0"
            {
                let rx = relax_to_real(x_expr, decl_sort, tighten_nonzero)?;
                return Some(Sexp::List(vec![
                    Sexp::Atom("or".into()),
                    Sexp::List(vec![Sexp::Atom(">=".into()), rx.clone(), Sexp::Atom("1.0".into())]),
                    Sexp::List(vec![
                        Sexp::Atom("<=".into()),
                        rx,
                        Sexp::List(vec![Sexp::Atom("-".into()), Sexp::Atom("1.0".into())]),
                    ]),
                ]));
            }

            let op = Operator::of(h)?;
            match op {
                Operator::Div => {
                    let [a, b] = args else { return None };
                    Some(Sexp::List(vec![
                        Sexp::Atom("/".into()),
                        relax_to_real(a, decl_sort, tighten_nonzero)?,
                        relax_to_real(b, decl_sort, tighten_nonzero)?,
                    ]))
                }
                Operator::Mod => {
                    let [a, b] = args else { return None };
                    parse_const_int(b)?;
                    relax_to_real(a, decl_sort, tighten_nonzero)
                }
                Operator::Abs => {
                    let [a] = args else { return None };
                    if let Some(c) = parse_const_int(a) {
                        return Some(Sexp::Atom(format!("{}.0", c.abs())));
                    }
                    let ra = relax_to_real(a, decl_sort, tighten_nonzero)?;
                    Some(Sexp::List(vec![
                        Sexp::Atom("ite".into()),
                        Sexp::List(vec![
                            Sexp::Atom("<".into()),
                            ra.clone(),
                            Sexp::Atom("0.0".into()),
                        ]),
                        Sexp::List(vec![Sexp::Atom("-".into()), ra.clone()]),
                        ra,
                    ]))
                }
                Operator::Annotated => {
                    let inner = args.first()?;
                    relax_to_real(inner, decl_sort, tighten_nonzero)
                }
                Operator::Add
                | Operator::Sub
                | Operator::Mul
                | Operator::Lt
                | Operator::Le
                | Operator::Gt
                | Operator::Ge
                | Operator::Eq
                | Operator::Distinct
                | Operator::And
                | Operator::Or
                | Operator::Not
                | Operator::Implies
                | Operator::Xor
                | Operator::Ite => {
                    let mut out = Vec::with_capacity(items.len());
                    out.push(head.clone());
                    for a in args {
                        out.push(relax_to_real(a, decl_sort, tighten_nonzero)?);
                    }
                    Some(Sexp::List(out))
                }
                _ => None,
            }
        }
    }
}

/// A real model value rounded to nearest `BigInt` plus optional alternate rounding
/// (`floor`/`ceil`).
#[derive(Clone, Debug)]
enum RoundedVal {
    Int(BigInt, Option<BigInt>),
    Bool(bool),
}

/// Runs Z3 on a QF_NRA script with cancellation and timeout, returning the parsed model values.
fn run_z3_nra_model(
    script: &str,
    query_vars: &[(String, Sort)],
    timeout_ms: u64,
    cancel: &AtomicBool,
) -> Option<FxHashMap<String, RoundedVal>> {
    if cancel.load(Ordering::SeqCst) {
        return None;
    }
    let bin = std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into());
    let mut child = Command::new(bin)
        .args(["-in", "-smt2", &format!("-t:{timeout_ms}")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut inp = child.stdin.take()?;
    let script_owned = script.to_string();
    let writer = std::thread::spawn(move || {
        let _ = inp.write_all(script_owned.as_bytes());
    });
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms + 500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
    let _ = writer.join();
    let text = reader.join().ok()?;
    let mut resps = sexp::parse(&text).filter_map(Result::ok);
    let status = resps.next()?;
    if status.as_atom() != Some("sat") {
        return None;
    }
    let mut model = FxHashMap::default();
    if query_vars.is_empty() {
        return Some(model);
    }
    let sort_map: FxHashMap<&str, Sort> =
        query_vars.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    let values = resps.next()?;
    for pair in values.as_list()? {
        let Some([Sexp::Atom(name), val_sx]) = pair.as_list() else { continue };
        match sort_map.get(name.as_str()) {
            Some(Sort::Int) => {
                if let Some((primary, alt)) = parse_z3_real_rounded(val_sx) {
                    model.insert(name.clone(), RoundedVal::Int(primary, alt));
                }
            }
            Some(Sort::Bool) => {
                if let Some(b) = val_sx.as_atom().and_then(|s| match s {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                }) {
                    model.insert(name.clone(), RoundedVal::Bool(b));
                }
            }
            _ => {}
        }
    }
    Some(model)
}

/// Parses a Z3 Real literal (`400000.0`, `1.414?`, `(- 3.5)`, `(/ 10 3)`) into an exact rational
/// `(num, den)` with `den > 0`.
fn parse_z3_rational(e: &Sexp) -> Option<(BigInt, BigInt)> {
    match e {
        Sexp::Atom(s) => {
            let s = s.trim().trim_end_matches('?');
            if let Some((int_part, frac_part)) = s.split_once('.') {
                let frac_trimmed = &frac_part[..frac_part.len().min(30)];
                let combined = format!("{int_part}{frac_trimmed}");
                if combined.is_empty() || !combined.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let num = BigInt::parse_bytes(combined.as_bytes(), 10)?;
                let den = BigInt::from(10u32).pow(frac_trimmed.len() as u32);
                Some((num, den))
            } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
                Some((BigInt::parse_bytes(s.as_bytes(), 10)?, BigInt::one()))
            } else {
                None
            }
        }
        Sexp::List(items) => match items.as_slice() {
            [Sexp::Atom(op), x] if op == "-" => {
                let (n, d) = parse_z3_rational(x)?;
                Some((-n, d))
            }
            [Sexp::Atom(op), a, b] if op == "/" => {
                let (na, da) = parse_z3_rational(a)?;
                let (nb, db) = parse_z3_rational(b)?;
                let mut num = na * db;
                let mut den = da * nb;
                if den.is_zero() {
                    return None;
                }
                if den.is_negative() {
                    num = -num;
                    den = -den;
                }
                Some((num, den))
            }
            _ => None,
        },
    }
}

/// Rounds a Z3 Real value to `(nearest, optional_other_bracket)` without any floating-point loss.
fn parse_z3_real_rounded(e: &Sexp) -> Option<(BigInt, Option<BigInt>)> {
    let (num, den) = parse_z3_rational(e)?;
    let (floor, rem) = smt_div_mod(&num, &den);
    if rem.is_zero() {
        return Some((floor, None));
    }
    let ceil = &floor + 1;
    if &rem * 2 >= den { Some((ceil, Some(floor))) } else { Some((floor, Some(ceil))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euclidean_div_mod_all_signs() {
        for (a, b, q, r) in [
            (7, 3, 2, 1),
            (-7, 3, -3, 2),
            (-7, -3, 3, 2),
            (7, -3, -2, 1),
            (-6, 3, -2, 0),
            (-6, -3, 2, 0),
            (0, 5, 0, 0),
            (5, 0, 0, 0),
        ] {
            let (gq, gr) = smt_div_mod(&BigInt::from(a), &BigInt::from(b));
            assert_eq!((gq, gr), (BigInt::from(q), BigInt::from(r)), "({a}, {b})");
            if b != 0 {
                assert_eq!(BigInt::from(b) * BigInt::from(q) + BigInt::from(r), BigInt::from(a));
                assert!(r >= 0 && r < b.abs());
            }
        }
    }

    #[test]
    fn z3_real_rounding_preserves_wide_integers() {
        let wide = "31250000038162500000000.0";
        let sx = sexp::parse(wide).next().unwrap().unwrap();
        assert_eq!(
            parse_z3_real_rounded(&sx),
            Some((BigInt::parse_bytes(b"31250000038162500000000", 10).unwrap(), None))
        );

        let approx = sexp::parse("1.75?").next().unwrap().unwrap();
        assert_eq!(parse_z3_real_rounded(&approx), Some((BigInt::from(2), Some(BigInt::from(1)))));

        let neg_frac = sexp::parse("(- (/ 7 3))").next().unwrap().unwrap();
        assert_eq!(
            parse_z3_real_rounded(&neg_frac),
            Some((BigInt::from(-2), Some(BigInt::from(-3))))
        );
    }

    #[test]
    fn const_prop_and_exact_eval_refutes_fixed_inputs() {
        let transcript = "\
(declare-const |x@1| Int)
(declare-const |y@2| Int)
(declare-const |g@3| Bool)
(assert (= |g@3| (and (= |x@1| 100000000000000000000) (= |y@2| 100000000000000000000))))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into()), ("y".into(), "|y@2|".into())];
        let got = refute(transcript, "|g@3|", "(< (* |x@1| |y@2|) 100)", &cex, 2000, &cancel);
        assert_eq!(
            got,
            Some(vec![
                ("x".into(), "100000000000000000000".into()),
                ("y".into(), "100000000000000000000".into()),
            ])
        );
    }

    #[test]
    fn valid_property_has_zero_false_positives() {
        let transcript = "\
(declare-const |x@1| Int)
(assert (and (<= 1 |x@1|) (<= |x@1| 1000)))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into())];
        let got = refute(transcript, "true", "(>= (* |x@1| |x@1|) |x@1|)", &cex, 2000, &cancel);
        assert_eq!(got, None);
    }

    #[test]
    fn quantified_active_assertion_is_never_falsely_validated() {
        let transcript = "\
(declare-const |x@1| Int)
(assert (= |x@1| 5))
(assert (forall ((i Int)) (> i 0)))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into())];
        let got = refute(transcript, "true", "(= |x@1| 0)", &cex, 2000, &cancel);
        assert_eq!(got, None);
    }

    #[test]
    fn denominator_singularity_refutes_nonlinear_pole() {
        let z3 = std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into());
        if Command::new(&z3).arg("--version").output().is_err() {
            return;
        }
        let transcript = "\
(declare-const |x@1| Int)
(assert (and (<= 1000000000 |x@1|) (<= |x@1| 100000000000)))
(declare-const |b@2| Int)
(assert (= |b@2| (- (div 100000000000000000000 |x@1|) 10000000000)))
(declare-const |g@3| Bool)
(assert (= |g@3| (not (= |b@2| 0))))
(declare-const |q@4| Int)
(assert (= |q@4| (div 100000000000000000000 |b@2|)))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into())];
        let got = refute(transcript, "|g@3|", "(< |q@4| 1000000000000000)", &cex, 5000, &cancel);
        let vals = got.expect("should find pole counterexample");
        let x: BigInt = vals[0].1.parse().unwrap();
        let b = BigInt::parse_bytes(b"100000000000000000000", 10).unwrap() / &x
            - BigInt::from(10_000_000_000i64);
        assert!(!b.is_zero());
        let q = BigInt::parse_bytes(b"100000000000000000000", 10).unwrap() / &b;
        assert!(q >= BigInt::from(1_000_000_000_000_000i64));
    }

    #[test]
    fn let_define_fun_and_push_pop_scoping() {
        let transcript = "(push 1)
(declare-const |x@1| Int)
(assert (= |x@1| 999))
(pop 1)
(push 1)
(define-fun sq ((n Int)) Int (* n n))
(declare-const |x@1| Int)
(declare-const |g@1| Bool)
(declare-const |g@2| Bool)
(declare-const |g@3| Bool)
(assert (= |g@1| (= |x@1| 7)))
(assert (= |g@2| (and |g@1| (> |x@1| 0))))
(assert (= |g@3| (or |g@2| (and |g@1| (<= |x@1| 0)))))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into())];
        let goal = "(let ((s (sq |x@1|))) (< s 40))";
        let got = refute(transcript, "|g@3|", goal, &cex, 2000, &cancel);
        assert_eq!(got, Some(vec![("x".into(), "7".into())]));
    }

    #[test]
    fn full_nra_refutes_non_singularity_polynomial_bug() {
        let z3 = std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into());
        if Command::new(&z3).arg("--version").output().is_err() {
            return;
        }
        let transcript = "(declare-const |x@1| Int)
(declare-const |y@2| Int)
(assert (and (<= 100 |x@1|) (<= |x@1| 10000)))
(assert (and (<= 100 |y@2|) (<= |y@2| 10000)))
(assert (<= (* |x@1| |y@2|) 5000000))
";
        let cancel = AtomicBool::new(false);
        let cex = vec![("x".into(), "|x@1|".into()), ("y".into(), "|y@2|".into())];
        // False assertion: x^2 + y^2 < 50_000_000 (e.g. x=8000, y=500 violates it while x*y <=
        // 5e6).
        let goal = "(< (+ (* |x@1| |x@1|) (* |y@2| |y@2|)) 50000000)";
        let got = refute(transcript, "true", goal, &cex, 5000, &cancel);
        let vals = got.expect("should find polynomial counterexample");
        let x: BigInt = vals[0].1.parse().unwrap();
        let y: BigInt = vals[1].1.parse().unwrap();
        assert!(x >= BigInt::from(100) && x <= BigInt::from(10000));
        assert!(y >= BigInt::from(100) && y <= BigInt::from(10000));
        assert!(&x * &y <= BigInt::from(5_000_000));
        assert!(&x * &x + &y * &y >= BigInt::from(50_000_000));
    }
}
