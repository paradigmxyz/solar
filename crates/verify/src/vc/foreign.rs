//! Calls to a contract instance this contract pinned at deployment.
//!
//! A state variable `C c = new C(..)` that nothing but that initializer ever writes holds, in
//! every state after the constructor, an address where the deployment put C's runtime code:
//! `new` reverts where the creation fails, and C's code can never remove itself (no
//! `selfdestruct`, `delegatecall` or `callcode` in it, its bases or any library; see
//! `Vc::keeps_code`). No `delegatecall` into this contract is part of the trusted base, so
//! nothing else writes the variable.
//!
//! A high-level call `c.f(args)` then runs C's `f` on C's own storage at that address, with
//! `msg.sender` this contract and no value. When `f` (with its modifiers and every function it
//! calls) makes no external call, creation, call through a pointer or `try`, the call cannot
//! reenter this contract and nothing else runs between the calls of a body: C's storage changes
//! only by the calls modelled here. That storage is an arbitrary state of C (other transactions
//! called C's functions directly) on entry, and again wherever outside code may have run since
//! the last modelled call: any other external call that is not static, a loop head, a call
//! replaced by its contract. It lives in the path state under `@ext.<variable>.<name>` (so
//! branches merge it and inlined callers see it), behind the marker `@exta.<variable>` holding
//! the address it is for; forgetting sets the marker to a term no address has, and the next
//! call starts from a fresh state.
//!
//! The callee's functions must carry no contract (so every one runs inlined, as in C) and C no
//! invariants, reentrancy lock or custom storage layout. A call that would refuse (an
//! unsupported construct in `f`) falls back to the generic external call. Running out of gas
//! and the call depth limit revert the call, and with it the caller outside a `try` (a `try`
//! is never modelled here); a succeeds-if does not count them, as for every other call.
use super::{R, Val, Var, Vc};
use crate::{
    prog::{Contract, FREE, Func},
    ty::Ty,
    walk,
};
use solar_parse::{
    ast::{self, Expr, ExprKind, StmtKind},
    interface::{Span, data_structures::map::FxHashSet},
};

/// The model's ghosts that stand for state every account shares: not part of an account's
/// storage.
const SHARED: [&str; 3] = ["__balance", "__code_epoch", "__time"];

/// The term a forgotten store's marker holds: no address is negative.
const FORGOTTEN: &str = "(- 1)";

fn value_ty(t: &Ty) -> bool {
    matches!(
        t,
        Ty::Uint(_)
            | Ty::Int(_)
            | Ty::Bool
            | Ty::Addr
            | Ty::Contract(_)
            | Ty::Bytes(_)
            | Ty::Enum(..)
    )
}

/// Whether `e` is `new cn(..)`, with or without call options.
fn is_new_of(e: &Expr<'_>, cn: &str) -> bool {
    let ExprKind::Call(callee, _) = &e.peel_parens().kind else { return false };
    let callee = match &callee.kind {
        ExprKind::CallOptions(c, _) => &**c,
        _ => &**callee,
    };
    matches!(&callee.kind, ExprKind::New(t)
        if matches!(&t.kind, ast::TypeKind::Custom(p) if p.last().as_str() == cn))
}

impl<'p, 'a> Vc<'p, 'a> {
    /// The contract whose deployed instance state variable `n` holds in every state after the
    /// constructor (see the module docs), or None.
    fn pinned_instance(&self, n: &str) -> Option<&'p Contract<'a>> {
        let c = self.c;
        if c.kind != ast::ContractKind::Contract || c.shared.iter().any(|s| s == n) {
            return None;
        }
        let sv = c.state.iter().find(|s| s.name == n)?;
        if sv.constant || sv.ghost || sv.transient {
            return None;
        }
        let Ty::Contract(cn) = &sv.ty else { return None };
        if !is_new_of(sv.init?, cn) {
            return None;
        }
        let callee = self.prog.contract(cn)?;
        if callee.kind != ast::ContractKind::Contract
            || std::ptr::eq(callee, c)
            || !self.keeps_code(cn)
        {
            return None;
        }
        // Only this contract's own code writes its storage: no `delegatecall` or `callcode`
        // runs other code on it (none in it, its bases or any library, see `keeps_code`), and no
        // assembly in it or in a library or free function it may run reaches raw slots. Then no
        // code of this contract may assign the variable at all, the constructor included: the
        // initializer is its only write.
        if !self.keeps_code(&c.name) {
            return None;
        }
        let mut asm = false;
        let libs = self
            .prog
            .contracts
            .iter()
            .filter(|k| k.kind == ast::ContractKind::Library || k.name == FREE)
            .flat_map(|k| k.funcs.iter().chain(&k.overridden).map(|f| f.item));
        let own = c
            .funcs
            .iter()
            .chain(&c.overridden)
            .map(|f| f.item)
            .chain(c.modifiers.values().copied())
            .chain(c.base_ctors.iter().map(|(_, f)| *f));
        for item in own.chain(libs) {
            for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
                walk::all_stmts(s, &mut |s| asm |= matches!(s.kind, StmtKind::Assembly(_)));
            }
        }
        if asm {
            return None;
        }
        let mut written = false;
        {
            let mut visit = |e: &'a Expr<'a>| {
                walk::sub_exprs(e, &mut |x| {
                    let l = match &x.kind {
                        ExprKind::Assign(l, ..) | ExprKind::Delete(l) => &**l,
                        ExprKind::Unary(op, l) if op.kind.has_side_effects() => &**l,
                        _ => return,
                    };
                    walk::sub_exprs(l, &mut |y| {
                        written |= matches!(&y.kind, ExprKind::Ident(i) if i.as_str() == n);
                    });
                })
            };
            let items = c
                .funcs
                .iter()
                .chain(&c.overridden)
                .map(|f| f.item)
                .chain(c.modifiers.values().copied())
                .chain(c.base_ctors.iter().map(|(_, f)| *f));
            for item in items {
                for m in item.header.modifiers.iter() {
                    for a in m.arguments.exprs() {
                        visit(a);
                    }
                }
                for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
                    walk::all_stmts(s, &mut |s| {
                        walk::stmt_exprs(s, &mut visit);
                        for g in self.stmt_specs(s, "ghost") {
                            visit(g.expr);
                        }
                    });
                }
            }
            let inits = c.state.iter().filter_map(|s| s.init);
            for e in inits.chain(c.base_args.values().flat_map(|a| a.exprs())) {
                visit(e);
            }
        }
        if written {
            return None;
        }
        Some(callee)
    }

    /// The storage of an instance of `callee`: its state variables but the shared ghosts.
    fn foreign_names(callee: &Contract<'_>) -> Vec<(String, Ty)> {
        callee
            .state
            .iter()
            .filter(|s| !s.constant && !SHARED.contains(&s.name.as_str()))
            .map(|s| (s.name.clone(), s.ty.clone()))
            .collect()
    }

    /// Outside code may have run: every pinned instance's storage is unknown again.
    pub(super) fn forget_foreign(&mut self) {
        let keys: Vec<String> =
            self.env.keys().filter(|k| k.starts_with("@exta.")).cloned().collect();
        for k in keys {
            self.env.insert(k, Self::val(Ty::Addr, FORGOTTEN.to_string()));
        }
    }

    /// Makes sure the store of pinned variable `n` is the one of address term `addr`: when it
    /// is not (never used, forgotten, or for another address), an arbitrary state of `callee`.
    fn foreign_store(&mut self, n: &str, addr: &str, callee: &'p Contract<'a>) {
        let mk = format!("@exta.{n}");
        if self.env.get(&mk).is_some_and(|v| v.t == addr) {
            return;
        }
        for (sv, ty) in Self::foreign_names(callee) {
            let v = self.fresh_var(&format!("ext.{n}.{sv}"), &ty);
            self.env.insert(format!("@ext.{n}.{sv}"), v);
        }
        self.env.insert(mk, Self::val(Ty::Addr, addr.to_string()));
    }

    /// `c.m(args)` on a pinned state variable `c` (see the module docs): the results, or None
    /// when the call is not modelled here (the caller then models it as any external call).
    pub(super) fn foreign_call(
        &mut self,
        base: &'a Expr<'a>,
        bv: &Var,
        m: &str,
        args: &[Val],
        has_opts: bool,
        span: Span,
    ) -> R<Option<Vec<Val>>> {
        if has_opts
            || self.spec
            || self.in_ctor
            || self.delegate
            || self.in_library()
            || !self.bound.is_empty()
            || self.try_call == Some(span)
            || !self.env.contains_key("this")
        {
            return Ok(None);
        }
        let ExprKind::Ident(id) = &base.peel_parens().kind else { return Ok(None) };
        let n = self.key(id);
        // the state variable itself, not a local of its name
        if n != id.as_str() || self.env.contains_key(&Self::st_key(&n)) {
            return Ok(None);
        }
        let Some(callee) = self.pinned_instance(&n) else { return Ok(None) };
        if !callee.invariants.is_empty()
            || callee.lock.is_some()
            || callee.lock_expr.is_some()
            || callee.custom_layout
            || !callee.shared.is_empty()
            || callee.funcs.iter().chain(&callee.overridden).any(|f| {
                !f.requires.is_empty()
                    || !f.ensures.is_empty()
                    || !f.succeeds.is_empty()
                    || f.trusted
            })
        {
            return Ok(None);
        }
        let named: Vec<&'p Func<'a>> =
            callee.funcs.iter().filter(|f| f.name == m && !f.item.kind.is_constructor()).collect();
        if named.is_empty() {
            // the getter of a public state variable of a value type
            let Some(sv) = callee.state.iter().find(|s| s.name == m) else { return Ok(None) };
            if !args.is_empty() || sv.constant || sv.ghost || !value_ty(&sv.ty) {
                return Ok(None);
            }
            self.foreign_store(&n, &bv.t, callee);
            let v = self.env[&format!("@ext.{n}.{m}")].clone();
            self.assume(&format!("(not (= {} 0))", bv.t));
            return Ok(Some(vec![v]));
        }
        let [f] = named[..] else { return Ok(None) };
        if !f.is_entry()
            || f.params.len() != args.len()
            || !f.params.iter().chain(&f.rets).all(|(_, t)| value_ty(t))
            || self.calls_out(callee, f.item, &mut FxHashSet::default())
        {
            return Ok(None);
        }
        // A trial run, whose checks are skipped and whose solver state is popped, tells whether
        // `f` runs here at all.
        let snap = self.snapshot();
        self.smt.send("(push 1)\n");
        self.trial += 1;
        let r = self.foreign_run(&n, callee, f, &bv.t, args, span);
        self.trial -= 1;
        self.smt.send("(pop 1)\n");
        self.restore(snap);
        if r.is_err() {
            return Ok(None);
        }
        let out = self.foreign_run(&n, callee, f, &bv.t, args, span)?;
        if !f.is_static() {
            // C's storage changed: what view calls of it read changed with it
            self.bump_code_epoch();
        }
        self.assume(&format!("(not (= {} 0))", bv.t));
        Ok(Some(out))
    }

    /// Runs `f` of `callee` at address `addr` on the store of pinned variable `n`, as an
    /// internal call of `callee` runs it, with `msg.sender` this contract and no value.
    fn foreign_run(
        &mut self,
        n: &str,
        callee: &'p Contract<'a>,
        f: &'p Func<'a>,
        addr: &str,
        args: &[Val],
        span: Span,
    ) -> R<Vec<Val>> {
        self.foreign_store(n, addr, callee);
        let names = Self::foreign_names(callee);
        let saved = self.env.clone();
        // Only C's storage, the shared ghosts and the call's own context reach C's code: none
        // of this contract's state (shadowed or not) nor any pinned store.
        let own: FxHashSet<&str> =
            self.c.state.iter().map(|s| s.name.as_str()).filter(|s| !SHARED.contains(s)).collect();
        let mut env = saved.clone();
        env.retain(|k, _| {
            !k.starts_with("@st.")
                && !k.starts_with("@ext.")
                && !k.starts_with("@exta.")
                && !k.starts_with("@host.")
                && !own.contains(&k.as_str())
        });
        for (sv, _) in &names {
            env.insert(sv.clone(), saved[&format!("@ext.{n}.{sv}")].clone());
        }
        let this = saved["this"].clone();
        let cty = Ty::Contract(callee.name.clone());
        env.insert("this".into(), Var { ty: cty, t: addr.to_string(), len: None });
        env.insert("msg.sender".into(), Var { ty: Ty::Addr, t: this.t, len: None });
        env.insert("msg.value".into(), Self::val(Ty::Uint(256), "0".to_string()));
        self.env = env;
        let sig = self.fresh_var("msg.sig", &Ty::Bytes(32));
        self.env.insert("msg.sig".into(), sig);
        let data = self.fresh_var("msg.data", &Ty::Opaque);
        self.env.insert("msg.data".into(), data);
        let host = std::mem::replace(&mut self.host, callee);
        let r = self.internal_call(callee, f, args.to_vec(), span, false);
        self.host = host;
        let inner = std::mem::replace(&mut self.env, saved);
        let r = r?;
        for (sv, ty) in &names {
            let v = match inner.get(sv) {
                Some(v) => v.clone(),
                None => self.fresh_var(&format!("ext.{n}.{sv}"), ty),
            };
            self.env.insert(format!("@ext.{n}.{sv}"), v);
        }
        for g in SHARED {
            if let Some(v) = inner.get(g)
                && self.env.contains_key(g)
            {
                self.env.insert(g.to_string(), v.clone());
            }
        }
        Ok(r)
    }
}
