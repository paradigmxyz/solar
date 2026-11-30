//! Bytes elements, and the memory references an `abi.*` encoding reads.
//!
//! A `bytes` or `string` value is an Int term that stands for its contents: the hash model
//! (`yul::hash_flat`) already hashes equal terms alike and only distinct contents apart, so the
//! length (`sv_blen`) and each byte (`sv_bbyte`, `bytes_byte_fn`) are functions of the term as
//! well. A write makes a fresh term with the same length and the written byte at its index; the
//! other bytes of the new term are not related to the old ones (an over-approximation).
use super::{R, Var, Vc};
use crate::{prog::Func, ty::Ty, walk};
use solar_parse::{
    ast::{self, Expr, ExprKind, StmtKind},
    interface::{Span, data_structures::map::FxHashMap},
};
use std::collections::BTreeSet;

impl<'p, 'a> Vc<'p, 'a> {
    /// Byte `i` of the bytes value `t`, a number below 256. The caller checks the index.
    pub(super) fn bytes_at(&mut self, t: &str, i: &str) -> String {
        // the same function as the byte reads of literals, packed encodings and assembly use
        let byte = self.bytes_byte_fn();
        let x = format!("({byte} {t} {i})");
        if self.bound.is_empty() {
            self.smt.send(&format!("(assert {})\n", Ty::Uint(8).range(&x).unwrap()));
        }
        x
    }

    /// `b[i] = v` on bytes `b`: it panics unless `i` is below the length, and gives the new value
    /// of `b`, of the same length and with `v` at `i`. The facts about the new term hold on this
    /// path only.
    pub(super) fn bytes_store(&mut self, b: &Var, i: &Var, v: Var, span: Span) -> Var {
        let len = match &b.len {
            Some(l) => l.clone(),
            None => self.opaque_len(&b.t),
        };
        self.panic_unless(
            &format!("(and (<= 0 {}) (< {} {len}))", i.t, i.t),
            "bytes index may be out of bounds",
            span,
        );
        let t = self.decl("bytes", &Ty::Opaque);
        let nlen = self.opaque_len(&t);
        self.assume(&format!("(= {nlen} {len})"));
        // A `bytes1` (or a string literal of one byte, which converts to one) is the number its
        // byte spells; anything else is left unknown.
        let v = Self::coerce(&Ty::Bytes(8), v);
        if matches!(v.ty, Ty::Bytes(8) | Ty::Uint(8) | Ty::Lit) {
            let at = self.bytes_at(&t, &i.t);
            self.assume(&format!("(= {at} {})", v.t));
        }
        Var { ty: Ty::Opaque, t, len: b.len.clone() }
    }

    /// Whether `e` may bind the name `n` to another object: an assignment to `n` itself (or to
    /// a tuple holding it), or `delete n`. Writes into the object `n` refers to do not count.
    pub(super) fn rebinds(e: &'a Expr<'a>, n: &str) -> bool {
        fn names(l: &Expr<'_>, n: &str) -> bool {
            match &l.peel_parens().kind {
                ExprKind::Ident(i) => i.as_str() == n,
                ExprKind::Tuple(xs) => {
                    xs.iter().filter_map(|x| x.as_ref().unspan()).any(|x| names(x, n))
                }
                _ => false,
            }
        }
        let mut hit = false;
        walk::sub_exprs(e, &mut |x| match &x.kind {
            ExprKind::Assign(l, ..) | ExprKind::Delete(l) if names(l, n) => hit = true,
            _ => {}
        });
        hit
    }

    /// Whether the body of `f` (with its modifiers) may bind its parameter `n` to another
    /// object. The caller's object then keeps only what was written before, which the value
    /// `n` ends with does not tell.
    pub(super) fn mem_param_rebound(&self, f: &'p Func<'a>, n: &str) -> bool {
        let mut hit = false;
        for s in self.fn_stmts(f) {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| hit |= Self::rebinds(e, n));
            });
        }
        hit
    }

    /// The values an `abi.*` encoding in a hash reads, given the values its arguments had when
    /// evaluated (`hash_args`). Solidity encodes memory only after every argument ran, so a
    /// reference argument (bytes, string, array, struct) is encoded with the contents its object
    /// has then: for a local memory name that no later argument binds to another object, the
    /// value the name has once every argument ran, which replaces the earlier one in `vals`.
    /// Value arguments are encoded as evaluated. Returns false, leaving `vals` alone, when some
    /// reference argument is anything else, so that its encoded contents are not known.
    pub(super) fn encoded_after_args(
        &mut self,
        argv: &[&'a Expr<'a>],
        kind: &str,
        vals: &mut [Var],
    ) -> R<bool> {
        let [a] = argv else { return Ok(false) };
        let ExprKind::Call(_, inner) = &a.kind else { return Ok(false) };
        if !matches!(kind, "encode" | "encodePacked" | "encodeWithSelector") {
            return Ok(false);
        }
        let xs: Vec<&'a Expr<'a>> = inner.exprs().collect();
        if xs.len() != vals.len() {
            return Ok(false);
        }
        let mut reread = vec![];
        for (k, x) in xs.iter().enumerate() {
            // An array or struct hashes as an unknown value anyway (`hash_arg`).
            if matches!(vals[k].ty, Ty::Arr(..) | Ty::Struct(_)) {
                return Ok(false);
            }
            if vals[k].ty != Ty::Opaque {
                continue;
            }
            let ExprKind::Ident(id) = &x.peel_parens().kind else { return Ok(false) };
            let key = self.key(id);
            if self.bound.iter().any(|b| b == id.as_str())
                || self.aliases.contains_key(&key)
                || !self.env.contains_key(&key)
                || self.copied_into_memory(x)
                || xs[k + 1..].iter().any(|y| Self::rebinds(y, id.as_str()))
            {
                return Ok(false);
            }
            reread.push(k);
        }
        for k in reread {
            vals[k] = self.eval(xs[k])?;
        }
        Ok(true)
    }
}

impl<'p, 'a> Vc<'p, 'a> {
    /// Bytes and strings are values here, like memory structs and arrays (see `memalias`), but
    /// neither alias check follows one stored into another memory object: a struct constructor
    /// or array literal holding it (`W(b)`, `[b]`), a field or element assigned it (`w.d = b`,
    /// `a[0] = b`), a tuple (`(c, z) = (b, 1)`), a conversion (`bytes(s)`). The object then has
    /// two names, which drift apart once either is written in place. Refuse a body where a
    /// bytes-holding memory name is stored so and then a name on either side is written in place
    /// (`x[i] = v`, `delete x[i]`) or passed to an internal call, which may write it.
    pub(super) fn bytes_share_check(&self, f: &'p Func<'a>) -> R<()> {
        let stmts = self.fn_stmts(f);
        // memory names and their types
        let mut mem: FxHashMap<String, Ty> = FxHashMap::default();
        let header = f.item.header.parameters.iter().zip(&f.params);
        for (p, (n, ty)) in header.chain(f.item.header.returns().iter().zip(&f.rets)) {
            if p.data_location == Some(ast::DataLocation::Memory) {
                mem.insert(n.clone(), ty.clone());
            }
        }
        let mut note = |v: &'a ast::VariableDefinition<'a>| {
            if v.data_location == Some(ast::DataLocation::Memory)
                && let Some(n) = v.name
            {
                mem.insert(n.as_str().to_string(), self.ty_of_decl(&v.ty));
            }
        };
        for s in &stmts {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => note(v),
                StmtKind::DeclMulti(vs, _) => {
                    vs.iter().filter_map(|v| v.as_ref().unspan()).for_each(&mut note)
                }
                _ => {}
            });
        }
        let mem = mem;
        let holds = |n: &String| mem.get(n).is_some_and(|t| self.holds_bytes(t, 0));
        let is_mem = |n: &String| mem.contains_key(n);
        // (stored names, receiving names, where)
        let mut stores: Vec<(Vec<String>, Vec<String>, Span)> = vec![];
        let mut written: BTreeSet<String> = BTreeSet::new();
        let mut store = |into: Vec<String>, from: &'a Expr<'a>, span: Span| {
            let mut roots = vec![];
            self.stored_roots(from, &mem, &mut roots);
            roots.retain(|r| holds(r));
            let into: Vec<String> = into.into_iter().filter(|n| is_mem(n)).collect();
            if !roots.is_empty() && !into.is_empty() {
                stores.push((roots, into, span));
            }
        };
        // the names an assignment to `l` stores into: none for an element that is a value
        // (`b[i]` of bytes)
        let targets = |l: &'a Expr<'a>| -> Vec<String> {
            match self.chain_ty(l, &mem) {
                Some(t) if !self.holds_bytes(&t, 0) => vec![],
                _ => walk::root(l),
            }
        };
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::DeclSingle(v) => {
                        if let (Some(n), Some(i)) = (v.name, v.initializer.as_deref()) {
                            store(vec![n.as_str().to_string()], i, s.span);
                        }
                    }
                    StmtKind::DeclMulti(vs, e) => {
                        let names = vs
                            .iter()
                            .filter_map(|v| v.as_ref().unspan())
                            .filter_map(|v| v.name.map(|n| n.as_str().to_string()))
                            .collect();
                        store(names, e, s.span);
                    }
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Assign(l, op, r) => {
                            if op.is_none() {
                                store(targets(l), r, x.span);
                            }
                            Self::in_place_roots(l, &mut written);
                        }
                        ExprKind::Delete(l) => Self::in_place_roots(l, &mut written),
                        ExprKind::Unary(op, l) if op.kind.has_side_effects() => {
                            Self::in_place_roots(l, &mut written)
                        }
                        // only what an internal callee writes through its memory parameter: an
                        // external call ABI-copies its arguments.
                        ExprKind::Call(..) => written.extend(self.call_mem_writes(x)),
                        _ => {}
                    })
                });
            });
        }
        for (from, into, span) in stores {
            if let Some(n) = from.iter().chain(&into).find(|n| written.contains(*n)) {
                return Err((
                    span,
                    format!(
                        "bytes `{}` stored into `{}` may share memory with it, and `{n}` is written; shared bytes are not modelled",
                        from[0], into[0]
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether a value of type `t` is or holds a bytes or string.
    fn holds_bytes(&self, t: &Ty, depth: usize) -> bool {
        match t {
            Ty::Opaque => true,
            Ty::Arr(e, _) => self.holds_bytes(e, depth),
            Ty::Struct(n) if depth < 8 => self
                .prog
                .struct_fields(n)
                .is_none_or(|fs| fs.iter().any(|(_, ft)| self.holds_bytes(ft, depth + 1))),
            Ty::Struct(_) => true,
            _ => false,
        }
    }

    /// The names whose memory the value of `e` may hold: the roots of its access chains, but not
    /// under a call that copies its arguments (`abi.*`, hashing, `concat`) or a `.length`.
    fn stored_roots(&self, e: &'a Expr<'a>, mem: &FxHashMap<String, Ty>, out: &mut Vec<String>) {
        match &e.peel_parens().kind {
            ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..) => {
                // a value read out of memory (`b[i]`, `b.length`, `w.x`) holds no memory
                match self.chain_ty(e, mem) {
                    Some(t) if !self.holds_bytes(&t, 0) => {}
                    _ => out.extend(walk::root(e)),
                }
            }
            ExprKind::Call(callee, args) => {
                let copies = match &callee.peel_parens().kind {
                    ExprKind::Member(b, m) => {
                        matches!(&b.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == "abi" && self.prog.global("abi"))
                            || (m.as_str() == "concat"
                                && matches!(b.peel_parens().kind, ExprKind::Type(_)))
                    }
                    ExprKind::Ident(i) => {
                        matches!(
                            i.as_str(),
                            "keccak256"
                                | "sha256"
                                | "ripemd160"
                                | "ecrecover"
                                | "require"
                                | "assert"
                        ) && self.prog.global(i.as_str())
                    }
                    _ => false,
                };
                if copies {
                    return;
                }
                if let ExprKind::Member(b, _) = &callee.peel_parens().kind {
                    // A call on a memory name (`using for`) or a library or base contract
                    // (`L.f(b)`, `super.f(b)`) runs here and may return what it is passed;
                    // any other member call is external (an address, a contract instance,
                    // `this`) and returns fresh memory.
                    let internal = match &b.peel_parens().kind {
                        ExprKind::Ident(i) => {
                            mem.contains_key(i.as_str())
                                || i.as_str() == "super"
                                || self.contract_named(i.as_str()).is_some()
                        }
                        ExprKind::Member(..) | ExprKind::Index(..) => {
                            walk::root(b).iter().any(|r| mem.contains_key(r))
                        }
                        _ => false,
                    };
                    if !internal {
                        return;
                    }
                    self.stored_roots(b, mem, out);
                }
                for a in args.exprs() {
                    self.stored_roots(a, mem, out);
                }
            }
            _ => walk::sub_exprs_direct(e, &mut |x| self.stored_roots(x, mem, out)),
        }
    }

    /// The type of an access chain rooted at a memory name, when it is known: a field of a
    /// struct, an element of an array, a byte of bytes, a length.
    fn chain_ty(&self, e: &'a Expr<'a>, mem: &FxHashMap<String, Ty>) -> Option<Ty> {
        match &e.peel_parens().kind {
            ExprKind::Ident(i) => mem.get(i.as_str()).cloned(),
            ExprKind::Member(_, m) if m.as_str() == "length" => Some(Ty::Uint(256)),
            ExprKind::Member(b, m) => match self.chain_ty(b, mem)? {
                Ty::Struct(n) => {
                    let fs = self.prog.struct_fields(&n)?;
                    fs.iter().find(|(f, _)| f == m.as_str()).map(|(_, t)| t.clone())
                }
                _ => None,
            },
            ExprKind::Index(b, ast::IndexKind::Index(_)) => match self.chain_ty(b, mem)? {
                Ty::Arr(el, _) => Some(*el),
                Ty::Opaque => Some(Ty::Bytes(8)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The roots written in place by assigning to `l`: an element (`x[i]`, `w.d[i]`), where bytes
    /// are written in place, possibly within a tuple.
    fn in_place_roots(l: &'a Expr<'a>, out: &mut BTreeSet<String>) {
        match &l.peel_parens().kind {
            ExprKind::Tuple(xs) => {
                for x in xs.iter().filter_map(|x| x.as_ref().unspan()) {
                    Self::in_place_roots(x, out);
                }
            }
            ExprKind::Index(b, _) => out.extend(walk::root(b)),
            _ => {}
        }
    }
}
