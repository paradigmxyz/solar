//! Spec evaluation at concrete states, for `--spec-check` (see `crate::speccheck`).
//!
//! A sample binds every name a spec can read to a concrete term: the parameters, the returns, the
//! state the harness observed before and after the call, and the transaction context. What it
//! does not observe (ghost state, mapping entries at keys it did not read, storage it does not
//! model) stays an unconstrained constant, so a spec over it evaluates to neither true nor false.
use super::*;

/// A concrete value for one name.
pub(crate) enum Concrete {
    /// A literal of the name's sort.
    Term(String),
    /// A mapping read at the listed keys; its other entries are unconstrained.
    Map(Vec<(String, String)>),
}

/// The solver time one spec-check target may spend deciding its specs at samples. A spec the
/// sample's values do not settle is asked of the solver, both ways, at each sample: one it cannot
/// decide would cost two timeouts per sample, unbounded over the samples. Once the budget is
/// spent, such a spec is undetermined without asking, which is no evidence either way.
pub(crate) struct SampleBudget {
    left_ms: u64,
    /// Spec evaluations left undetermined because the budget was spent.
    pub(crate) skipped: usize,
}

impl SampleBudget {
    /// A budget of `timeouts` solver timeouts of `timeout_ms` each; none for a timeout of 0,
    /// which asks the solver for no limit, so every spec is asked as before.
    pub(crate) fn new(timeout_ms: u64, timeouts: u64) -> Option<Self> {
        (timeout_ms > 0).then(|| Self { left_ms: timeout_ms.saturating_mul(timeouts), skipped: 0 })
    }
}

/// The observed values of one execution.
pub(crate) struct Sample<'s> {
    /// Values of `msg.sender`, `this`, `block.timestamp` and the like.
    pub ctx: &'s [(&'static str, String)],
    pub args: &'s [String],
    pub pre: &'s [(String, Concrete)],
    /// The state after a normal return.
    pub post: Option<&'s [(String, Concrete)]>,
    /// The returned values, with `post`.
    pub rets: &'s [String],
}

impl<'p, 'a> Vc<'p, 'a> {
    /// Evaluates `specs` of `f` at `s`: in the pre-state, or with `s.post` in the post-state
    /// (`old` then reads the pre-state). Each answer is None when the observed values do not
    /// determine the spec.
    pub(crate) fn eval_sample(
        &mut self,
        f: &'p Func<'a>,
        s: &Sample<'_>,
        specs: &[&'p Spec<'a>],
    ) -> R<Vec<Option<bool>>> {
        // Each sample is its own solver scope, like a function's: what an earlier one declared
        // (a string literal's constant, a hash's axioms) was popped with it.
        self.smt.send("(push 1)\n");
        self.clear_scope();
        let r = self.eval_sample_inner(f, s, specs);
        self.smt.send("(pop 1)\n");
        r
    }

    fn eval_sample_inner(
        &mut self,
        f: &'p Func<'a>,
        s: &Sample<'_>,
        specs: &[&'p Spec<'a>],
    ) -> R<Vec<Option<bool>>> {
        self.init_env(false)?;
        self.cur_fn = Some((f.contract.clone(), f.name.clone()));
        for (n, t) in s.ctx {
            if let Some(v) = self.env.get_mut(*n) {
                v.t = t.clone();
            }
        }
        self.set_concrete(s.pre);
        for ((n, ty), t) in self.keyed_params(f).iter().zip(s.args) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: t.clone(), len: None });
        }
        self.rets = self.ret_keys(f);
        for (n, ty) in &self.keyed_rets(f) {
            let z = self.zero_var(ty);
            self.env.insert(n.clone(), z);
        }
        if let Some(post) = s.post {
            self.old = Some(self.env.clone());
            // What the sample did not observe after the call may differ from what it was
            // before: a fresh constant, not the pre-state's, or a spec relating the two (`x ==
            // old(x) + 1`) would be decided by an equation no execution showed.
            let c = self.c;
            for sv in c.state.iter().filter(|sv| !sv.constant && !sv.immutable) {
                let v = self.fresh_var(&sv.name, &sv.ty);
                self.env.insert(sv.name.clone(), v);
            }
            self.set_concrete(post);
            for ((n, ty), t) in self.keyed_rets(f).iter().zip(s.rets) {
                self.env.insert(n.clone(), Var { ty: ty.clone(), t: t.clone(), len: None });
            }
        }
        let mut out = vec![];
        for sp in specs {
            let v = self.eval_spec(sp.expr)?;
            out.push(match v.t.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                t => {
                    let t = t.to_string();
                    if self.sample_holds(&t) {
                        Some(true)
                    } else if self.sample_holds(&format!("(not {t})")) {
                        Some(false)
                    } else {
                        None
                    }
                }
            });
        }
        Ok(out)
    }

    /// Whether the solver proves `goal` at the sample, within what is left of the sample budget
    /// and the timeout; false once the budget is spent, without asking.
    fn sample_holds(&mut self, goal: &str) -> bool {
        let Some(budget) = &mut self.sample_budget else {
            return matches!(self.smt.check("true", goal, &[]), Res::Unsat);
        };
        if budget.left_ms == 0 {
            budget.skipped += 1;
            return false;
        }
        let ms = budget.left_ms.min(self.smt.timeout_ms());
        let t0 = std::time::Instant::now();
        let r = self.smt.check_with_timeout("true", goal, ms);
        // the time the query took, past its timeout too, comes out of the budget
        let spent = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
        let budget = self.sample_budget.as_mut().unwrap();
        budget.left_ms = budget.left_ms.saturating_sub(spent);
        matches!(r, Res::Unsat)
    }

    /// The state variables an entry point other than the constructor may write, or None when
    /// some entry point's writes are not known. The others keep what the constructor left them:
    /// the proofs may rest on that (inferred invariants, instances pinned at deployment), so the
    /// spec check of proved functions does not write them either.
    pub(crate) fn entry_writes(&self) -> Option<BTreeSet<String>> {
        let mut written = BTreeSet::new();
        for f in self.c.funcs.iter().filter(|f| f.is_entry() && !f.item.kind.is_constructor()) {
            written.extend(self.modset(f, &mut FxHashSet::default())?);
        }
        Some(written)
    }

    /// Binds the state variables of `vals` that the contract declares.
    fn set_concrete(&mut self, vals: &[(String, Concrete)]) {
        for (n, c) in vals {
            let Some(ty) = self.env.get(n).map(|v| v.ty.clone()) else { continue };
            let t = match c {
                Concrete::Term(t) => t.clone(),
                Concrete::Map(entries) => {
                    // (store (store |m@k| k0 v0) k1 v1)
                    let mut t = self.decl(n, &ty);
                    for (k, v) in entries {
                        t = format!("(store {t} {k} {v})");
                    }
                    t
                }
            };
            self.env.insert(n.clone(), Var { ty, t, len: None });
        }
    }
}
