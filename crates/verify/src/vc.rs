//! Verification-condition generation by guarded symbolic execution.
//!
//! State = (guard, env). `guard` is an SMT Bool naming the paths that reach the current point
//! without reverting; `env` maps every variable to its current SSA term. A reverting path
//! (require/revert/checked-arithmetic panic) simply drops out of the guard, which is exactly
//! Solidity's transaction semantics: reverted executions have no observable effect.
use crate::{
    broadcast,
    ghost::FnKey,
    lean::Role,
    prog::{Contract, FREE, Func, Program, Spec},
    smt::{Res, Smt},
    ty::{Ty, num, parse_ty_text, pow2},
    walk,
};
use num_bigint::BigInt;
use solar_parse::{
    ast::{self, BinOpKind, Expr, ExprKind, IndexKind, LitKind, Stmt, StmtKind, UnOpKind},
    interface::{
        Span,
        data_structures::map::{FxHashMap, FxHashSet},
        sym,
    },
};
use std::collections::{BTreeMap, BTreeSet};

mod ground;
mod horn;
mod infer;
mod sample;
mod yul;

pub(crate) use sample::{Concrete, Sample};

/// Modified state/storage variables, mapped to the top-level struct fields written (`None` =
/// whole variable or non-struct).
pub(super) type FieldModset = BTreeMap<String, Option<BTreeSet<String>>>;

fn merge_field(map: &mut FieldModset, var: String, field: Option<String>) {
    match field {
        None => {
            map.insert(var, None);
        }
        Some(f) => match map.entry(var) {
            std::collections::btree_map::Entry::Occupied(mut e) => {
                if let Some(set) = e.get_mut() {
                    set.insert(f);
                }
            }
            std::collections::btree_map::Entry::Vacant(e) => {
                let mut set = BTreeSet::new();
                set.insert(f);
                e.insert(Some(set));
            }
        },
    }
}

fn merge_modsets(dst: &mut FieldModset, src: FieldModset) {
    for (k, v) in src {
        match v {
            None => merge_field(dst, k, None),
            Some(fs) => {
                for f in fs {
                    merge_field(dst, k.clone(), Some(f));
                }
            }
        }
    }
}

fn is_builtin_state(name: &str) -> bool {
    matches!(name, "__balance" | "__created" | "__code_epoch" | "__time" | "__raw")
        || crate::prog::CALL_GHOSTS.contains(&name)
}

/// The 4-byte ABI selector carried by a call's calldata, for `__selector_calls`.
pub(super) enum SelectorKind {
    /// Calldata is shorter than 4 bytes (no 4-byte selector invoked).
    None,
    /// Known `bytes4` SMT term (unsigned integer in `[0, 2^32)`).
    Exact(String),
    /// Arbitrary calldata: may invoke an arbitrary 4-byte selector (bumping it by 1) or none.
    Unknown,
}

#[derive(Clone, Debug)]
enum ModSeg {
    Field(String),
    Index(String),
}

#[derive(Clone, Debug)]
struct ModPath {
    env_key: String,
    segs: Vec<ModSeg>,
    leaf_ty: Ty,
    span: Span,
}

type MemWrittenKey = (usize, usize, String);

struct MemWrittenFp<'p, 'a> {
    known: FxHashMap<MemWrittenKey, bool>,
    nodes: Vec<(MemWrittenKey, &'p Func<'a>, String)>,
}

#[derive(Clone)]
pub(super) struct FrameLocals<'p, 'a> {
    env: Env,
    aliases: FxHashMap<String, &'a Expr<'a>>,
    slocals: FxHashMap<String, Ty>,
    alias_env: FxHashMap<String, Env>,
    alias_owner: FxHashMap<String, &'p Contract<'a>>,
    raw_enums: FxHashSet<String>,
}

/// Active `try` statement context while evaluating its external call or `new` expression.
struct TryCtx {
    span: Span,
    sel: String,
    catch_all: bool,
    catch_state: Option<(String, Env)>,
}

/// Previous binding for a local declared in an inner lexical scope, restored on block exit.
struct SavedLocal<'p, 'a> {
    name: String,
    env: Option<Var>,
    alias: Option<&'a Expr<'a>>,
    slocal: Option<Ty>,
    alias_env: Option<Env>,
    alias_owner: Option<&'p Contract<'a>>,
    raw_enum: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Var {
    pub ty: Ty,
    pub t: String,
    pub len: Option<String>,
}
pub(crate) type Val = Var;
type Env = BTreeMap<String, Var>;
type R<T> = Result<T, (Span, String)>;

/// The first budget of an obligation's grounded query; the rest of its budget comes after the
/// full query (see `Enc::check`).
const GROUND_FIRST_MS: u64 = 3000;

/// The answer of a grounded query (`Enc::ground_query`).
pub(crate) enum Ground {
    Proved,
    /// A model of the query that satisfies every quantified fact: a counterexample.
    Refuted(Vec<(String, String)>),
    Open,
}

pub(crate) struct Failure {
    pub kind: String,
    pub span: Span,
    pub spec: Option<(String, Span)>,
    pub cex: Vec<(String, String)>,
    pub note: Option<String>,
}

pub(crate) struct FnReport {
    pub name: String,
    pub checks: usize,
    pub fails: Vec<Failure>,
    pub unsupported: Option<(Span, String)>,
    pub warnings: Vec<String>,
    /// What inference concluded about each loop of the function (its real run).
    pub inferred: Vec<infer::Inferred>,
}

#[derive(Clone)]
struct Frame {
    rets: Vec<(String, Ty)>,
    exits: Vec<(String, Env)>,
}

#[derive(Clone)]
struct LoopCtx {
    breaks: Vec<(String, Env)>,
    conts: Vec<(String, Env)>,
}

pub(crate) struct Opts {
    pub strict: bool,
    /// Infer loop invariants and termination measures (see `infer`).
    pub infer: bool,
    /// Also try a guard's bound alone as a loop's measure when no distance decreases.
    pub bound_measures: bool,
}

pub(crate) struct Vc<'p, 'a> {
    prog: &'p Program<'a>,
    c: &'p Contract<'a>,
    pub smt: Smt,
    n: usize,
    guard: String,
    env: Env,
    old: Option<Env>,
    frames: Vec<Frame>,
    loops: Vec<LoopCtx>,
    ph: Vec<(&'p Func<'a>, usize, FrameLocals<'p, 'a>)>,
    unchecked: bool,
    spec: bool,
    bound: Vec<String>,
    strict: bool,
    fails: Vec<Failure>,
    checks: usize,
    cex_terms: Vec<(String, String)>,
    depth: usize,
    declared_funs: FxHashSet<String>,
    splits: Vec<String>,
    /// The `value:` option of the call being evaluated (ETH it sends), consumed by external_call.
    call_value: Option<String>,
    /// Invariant terms assumed at function entry, before any branch: every path implies them, so a
    /// later check of the identical term (the state it reads is unchanged) needs no solver call.
    inv_entry: FxHashSet<String>,
    /// Path conditions under which the function reverts (revert, a failing require, a panic): a
    /// succeeds_if proof shows none is reachable. Loop havoc over-approximates the reachable
    /// states, so proving them unreachable is sound.
    pub(crate) revert_sites: Vec<String>,
    /// Active `try` statement context while evaluating its external call or creation.
    try_ctx: Option<TryCtx>,
    /// Whether the top-level function being verified is a non-payable entry point whose external
    /// dispatcher enforces `msg.value == 0`.
    non_payable_entry: bool,
    /// Stack of lexical scopes recording declarations so inner locals are removed (and any
    /// shadowed outer bindings restored) on block exit.
    local_scopes: Vec<Vec<SavedLocal<'p, 'a>>>,
    /// In a spec, the conditions under which the subexpression being evaluated matters: a
    /// ternary's arm, the right operand of `&&`, `||` or `==>`. A fact a spec-side call adds
    /// (its target has code, its interface's ensures) holds only under them.
    spec_cond: Vec<String>,
    /// While computing what entry points open under the reentrancy lock may write: their external
    /// calls run under the same lock, so they reach only those entry points again.
    lock_modset: std::cell::Cell<bool>,
    /// Calls `loop_targets` found writing a memory reference argument: (callee, argument root).
    mem_call_writes: std::cell::RefCell<Vec<(String, String)>>,
    /// Cached least-fixpoint results of `mem_param_written`, keyed by `(self.c ptr, func ptr, param)`.
    mem_written_cache: std::cell::RefCell<FxHashMap<MemWrittenKey, bool>>,
    /// Active least-fixpoint state while `mem_param_written` iterates over a recursive component.
    mem_written_fp: std::cell::RefCell<Option<MemWrittenFp<'p, 'a>>>,
    pub split_wins: usize,
    ranges: FxHashMap<String, crate::interval::Interval>,
    defs: FxHashMap<String, String>,
    warnings: Vec<String>,
    /// `@custom:reveal f(..)` being evaluated: unfold opaque `f` once
    reveal: Option<String>,
    /// structs whose invariant was already checked against the zero value in this function
    zero_checked: FxHashSet<String>,
    /// the function being verified (lemma cycles)
    cur_fn: Option<(String, String)>,
    /// The functions whose bodies are being inlined, innermost last: (contract, name).
    unfolding: Vec<(String, String)>,
    /// Houdini's per-candidate answers (refuted or not) by guard and term, for the function
    /// being verified.
    houdini_memo: FxHashMap<String, bool>,
    /// Every symbol `def` named in the function's scope, with its term (for grounded queries).
    all_defs: FxHashMap<String, String>,
    /// The quantified facts assumed in the function's scope, by their activation symbol: each
    /// is asserted as `(=> (and |qon| q) phi)` and the guard holds `q` (see `ground`).
    qfacts: FxHashMap<String, crate::sexp::Sexp>,
    /// The contracts of pure functions' spec applications, by function symbol: binder symbols
    /// and the body over them (see `pure_contract_axiom`).
    pure_axioms: FxHashMap<String, Option<(Vec<String>, crate::sexp::Sexp)>>,
    /// Where the function being verified starts in the solver transcript.
    fn_transcript_at: usize,
    rets: Vec<String>,
    aliases: FxHashMap<String, &'a Expr<'a>>,
    storage_param_out: Vec<Val>,
    /// The contract being verified: its state stays live (as `@host.<name>`) while library code
    /// runs, so external calls made from libraries havoc it and check its invariants.
    host: &'p Contract<'a>,
    /// Storage-pointer locals (and storage return variables) of the running function, mapped to
    /// their declared type.
    slocals: FxHashMap<String, Ty>,
    /// values of the callee's names a pointer returned by a function was built from
    alias_env: FxHashMap<String, Env>,
    /// library contract scope in which a returned storage pointer's expression resolves
    alias_owner: FxHashMap<String, &'p Contract<'a>>,
    /// the location a just-inlined function's storage return points at
    ret_alias: Option<(&'a Expr<'a>, Env, Option<&'p Contract<'a>>)>,
    ret_alias_out: Option<(&'a Expr<'a>, Env, Option<&'p Contract<'a>>)>,
    /// Defining contract of each function body being executed (empty inside a modifier), for
    /// `super`.
    cur: Vec<String>,
    /// Broadcast lemmas proved before this VC (see `crate::broadcast::prove_all`): only those
    /// are assumed.
    pub(crate) proved: FxHashMap<FnKey, bool>,
    /// Broadcast lemmas asserted for the whole VC of the function being verified.
    broadcast_on: FxHashSet<FnKey>,
    /// The function being verified, whose proof no broadcast it rests on may assume.
    cur_key: Option<FnKey>,
    /// Internal functions referenced as values in this VC, with the symbolic tag each stands for
    /// (see `fn_tag`).
    fn_tags: Vec<(&'p Contract<'a>, &'p Func<'a>, String)>,
    /// Slot constants of the state variables whose `.slot` assembly read in this VC.
    slot_consts: Vec<String>,
    /// keccak terms assembly computed in this VC: the byte length and value of each input.
    keccak_in: FxHashMap<String, (BigInt, String)>,
    /// State variables whose `.slot` assembly anywhere in the program reads: a raw `sstore` may
    /// write them.
    slot_taken: BTreeSet<String>,
    /// Enum variables of the running function that assembly assigned a raw word: their range is
    /// owed at each Solidity-level read and at return (`check_raw_enum`), not at the assignment.
    raw_enums: FxHashSet<String>,
    /// Infer loop invariants (`Opts::infer`).
    infer: bool,
    /// `Opts::bound_measures`.
    bound_measures: bool,
    /// Nesting depth of inference's trial runs: obligations met inside one are not checked.
    trial: usize,
    /// What inference concluded per loop on the real run.
    inferred: Vec<infer::Inferred>,
    /// Loop heads of the real run, for the Horn-clause fallback.
    loop_recs: Vec<infer::LoopRec>,
    /// Candidates the Horn-clause fallback proposed, per loop span.
    horn_hints: FxHashMap<Span, Vec<infer::Cand<'p, 'a>>>,
    /// The function being verified.
    cur_func: Option<&'p Func<'a>>,
    /// Guard and goal of each obligation that failed on the real run, for the Horn fallback.
    failed_goals: Vec<(String, String)>,
    /// `type(C).creationCode` values of this VC: the term and `C`.
    creation_code: FxHashMap<String, String>,
    /// Bytes terms that are `abi.encodePacked(P, ..)` with `P` a constant initcode prefix
    /// that runs straight to a halt without calling out (`quiet_initcode`): creating a
    /// contract from them runs no outside code.
    quiet_initcode: FxHashSet<String>,
    /// Leading 4-byte selector term of opaque `bytes` values produced by `abi.encodeWithSelector`,
    /// `abi.encodeWithSignature`, or `abi.encodeCall`. Cleared on any in-place `bytes` mutation.
    abi_selectors: FxHashMap<String, String>,
    /// Addresses this VC created with the code of a contract of the program (`new C`, or
    /// `create2` of `type(C).creationCode`), whose constructors run no outside code: each holds
    /// C's code or, where creation failed, none. Forgotten at any call that may run outside code.
    known_code: Vec<(String, String)>,
    /// SMT-LIB `(declare-datatypes ...)` preamble for structs, replayed into fresh residual
    /// solvers (`decide_residuals`).
    dt_decls: String,
}

fn is_atom(t: &str) -> bool {
    !t.contains(' ')
}

impl<'p, 'a> Vc<'p, 'a> {
    pub(crate) fn new(prog: &'p Program<'a>, c: &'p Contract<'a>, mut smt: Smt, o: &Opts) -> Self {
        let mut dt_decls = String::new();
        if !prog.structs.is_empty() {
            // Emit structs in topological order as separate datatype declarations so that
            // structs containing mappings/arrays of other structs (e.g. ERC-7201 storage
            // structs) do not trigger Z3's "datatype is not co-variant" check on mutually
            // recursive blocks.
            fn collect_struct_deps(t: &Ty, out: &mut Vec<String>) {
                match t {
                    Ty::Struct(s) => out.push(s.clone()),
                    Ty::Map(k, v) => {
                        collect_struct_deps(k, out);
                        collect_struct_deps(v, out);
                    }
                    Ty::Arr(e, _) => collect_struct_deps(e, out),
                    _ => {}
                }
            }
            let by_name: FxHashMap<&str, usize> =
                prog.structs.iter().enumerate().map(|(i, (n, _))| (n.as_str(), i)).collect();
            let mut order: Vec<usize> = Vec::with_capacity(prog.structs.len());
            let mut visited: FxHashSet<usize> = FxHashSet::default();
            let mut visiting: FxHashSet<usize> = FxHashSet::default();
            fn topo_visit(
                idx: usize,
                structs: &[(String, Vec<(String, Ty)>)],
                by_name: &FxHashMap<&str, usize>,
                visited: &mut FxHashSet<usize>,
                visiting: &mut FxHashSet<usize>,
                order: &mut Vec<usize>,
            ) {
                if visited.contains(&idx) || visiting.contains(&idx) {
                    return;
                }
                visiting.insert(idx);
                let mut deps = Vec::new();
                for (_, t) in &structs[idx].1 {
                    collect_struct_deps(t, &mut deps);
                }
                for d in deps {
                    if let Some(&di) = by_name.get(d.as_str()) {
                        topo_visit(di, structs, by_name, visited, visiting, order);
                    }
                }
                visiting.remove(&idx);
                visited.insert(idx);
                order.push(idx);
            }
            for i in 0..prog.structs.len() {
                topo_visit(i, &prog.structs, &by_name, &mut visited, &mut visiting, &mut order);
            }
            let mut pre = String::new();
            for &i in &order {
                let (n, fs) = &prog.structs[i];
                let mut fields: Vec<String> =
                    fs.iter().map(|(f, t)| format!("(|{n}.{f}| {})", t.sort())).collect();
                // a dynamic array field's length is part of the value too (hidden fields
                // after the declared ones), so equal struct values have equal lengths
                for f in dyn_fields(fs) {
                    fields.push(format!("(|{n}.{f}.length| Int)"));
                }
                dt_decls.push_str(&format!(
                    "(declare-datatypes ((|S.{n}| 0)) (((|mk.{n}| {}))))\n",
                    fields.join(" ")
                ));
            }
            pre.push_str(&dt_decls);
            // every zero value first: a field's zero may be another struct's (in an array)
            for &i in &order {
                let (n, _) = &prog.structs[i];
                pre.push_str(&format!("(declare-const |S.{n}.zero| |S.{n}|)\n"));
            }
            for &i in &order {
                let (n, fs) = &prog.structs[i];
                for f in dyn_fields(fs) {
                    pre.push_str(&format!("(assert (= (|{n}.{f}.length| |S.{n}.zero|) 0))\n"));
                }
                for (f, t) in fs {
                    pre.push_str(&format!("(assert (= (|{n}.{f}| |S.{n}.zero|) {}))\n", t.zero()));
                }
            }
            smt.send(&pre);
        }
        Vc {
            prog,
            c,
            smt,
            n: 0,
            guard: "true".into(),
            env: Env::new(),
            old: None,
            frames: vec![],
            loops: vec![],
            ph: vec![],
            unchecked: false,
            spec: false,
            bound: vec![],
            strict: o.strict,
            fails: vec![],
            checks: 0,
            cex_terms: vec![],
            depth: 0,
            declared_funs: FxHashSet::default(),
            splits: vec![],
            split_wins: 0,
            call_value: None,
            inv_entry: FxHashSet::default(),
            revert_sites: vec![],
            try_ctx: None,
            non_payable_entry: false,
            local_scopes: vec![],
            spec_cond: vec![],
            lock_modset: std::cell::Cell::new(false),
            mem_call_writes: Default::default(),
            mem_written_cache: Default::default(),
            mem_written_fp: Default::default(),
            ranges: Default::default(),
            defs: Default::default(),
            warnings: vec![],
            reveal: None,
            zero_checked: FxHashSet::default(),
            cur_fn: None,
            unfolding: vec![],
            houdini_memo: FxHashMap::default(),
            all_defs: FxHashMap::default(),
            qfacts: FxHashMap::default(),
            pure_axioms: FxHashMap::default(),
            fn_transcript_at: 0,
            rets: vec![],
            aliases: Default::default(),
            storage_param_out: vec![],
            host: c,
            cur: vec![],
            slocals: FxHashMap::default(),
            alias_env: Default::default(),
            alias_owner: Default::default(),
            ret_alias: None,
            ret_alias_out: None,
            proved: FxHashMap::default(),
            broadcast_on: FxHashSet::default(),
            cur_key: None,
            fn_tags: vec![],
            slot_consts: vec![],
            keccak_in: FxHashMap::default(),
            slot_taken: yul::slot_taken(prog),
            raw_enums: FxHashSet::default(),
            infer: o.infer,
            bound_measures: o.bound_measures,
            trial: 0,
            inferred: vec![],
            loop_recs: vec![],
            horn_hints: FxHashMap::default(),
            cur_func: None,
            failed_goals: vec![],
            creation_code: FxHashMap::default(),
            quiet_initcode: FxHashSet::default(),
            abi_selectors: FxHashMap::default(),
            known_code: vec![],
            dt_decls,
        }
    }

    /// A fact the model needs to go on, not a property of the program: proved on this path and
    /// then assumed, or else the function is not modelled (with a witness when the solver has
    /// one), never a failure blamed on the code.
    fn must_hold(&mut self, phi: &str, why: &str, span: Span) -> R<()> {
        if self.guard == "false" || phi == "true" {
            return Ok(());
        }
        let cex = self.cex_terms.clone();
        let guard = self.guard.clone();
        match self.smt.check(&guard, phi, &cex) {
            Res::Unsat => {
                self.assume(phi);
                Ok(())
            }
            Res::Sat(cex) if !cex.is_empty() => {
                let w: Vec<String> =
                    cex.iter().take(6).map(|(n, v)| format!("{n} = {v}")).collect();
                Err((span, format!("{why}; e.g. {}", w.join(", "))))
            }
            Res::Sat(_) => Err((span, why.to_string())),
            Res::Unknown(r) => Err((span, format!("{why} (solver returned {r})"))),
        }
    }

    /// Forgets what the solver scope being popped declared.
    fn clear_scope(&mut self) {
        self.declared_funs.clear();
        self.fn_tags.clear();
        self.slot_consts.clear();
        self.keccak_in.clear();
        self.raw_enums.clear();
        self.creation_code.clear();
        self.quiet_initcode.clear();
        self.abi_selectors.clear();
        self.known_code.clear();
    }

    /// Whether running `item` of contract `c` (its body, its modifiers and every function it
    /// calls) may run code outside the program: an external or low-level call, a creation, a
    /// call through a pointer, or assembly that calls, creates or self-destructs. Conservative:
    /// any call it cannot resolve counts.
    fn calls_out(
        &self,
        c: &'p Contract<'a>,
        item: &'a ast::ItemFunction<'a>,
        seen: &mut FxHashSet<usize>,
    ) -> bool {
        if !seen.insert(item as *const _ as usize) {
            return false;
        }
        let mut stmts: Vec<&'a Stmt<'a>> = item.body.iter().flat_map(|b| b.stmts.iter()).collect();
        for m in item.header.modifiers.iter() {
            let name = m.name.last().as_str();
            match c.modifiers.get(name) {
                Some(md) => stmts.extend(md.body.iter().flat_map(|b| b.stmts.iter())),
                // a base constructor's arguments (its body is checked with the base constructors)
                None if self.prog.contract(name).is_some() => {}
                None => return true,
            }
            for a in m.arguments.exprs() {
                let mut out = false;
                walk::sub_exprs(a, &mut |x| out |= self.expr_calls_out(c, x, seen));
                if out {
                    return true;
                }
            }
        }
        let mut out = false;
        let quiet = self.quiet_initcode_locals(c, &stmts);
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::Assembly(a) => {
                        let mut w = BTreeSet::new();
                        let mut all = false;
                        yul::asm_effects(&a.block, &mut w, &mut all, false, &quiet);
                        out |= all || w.contains("__staticcalls");
                    }
                    StmtKind::Try(_) => out = true,
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| out |= self.expr_calls_out(c, x, seen))
                });
            });
        }
        out
    }

    /// Whether call expression `e` in contract `c` may run code outside the program (see
    /// `calls_out`); false for anything that is no call.
    fn expr_calls_out(
        &self,
        c: &'p Contract<'a>,
        e: &'a Expr<'a>,
        seen: &mut FxHashSet<usize>,
    ) -> bool {
        let ExprKind::Call(callee, args) = &e.kind else { return false };
        let n = args.exprs().count();
        let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
        // a name some contract or interface of the program declares as a function: a member
        // call by that name may be an external call
        let external_name = |m: &str| {
            self.prog.contracts.iter().any(|k| {
                k.kind != ast::ContractKind::Library && k.funcs.iter().any(|f| f.name == m)
            })
        };
        let through =
            |owner: &'p Contract<'a>, fs: Vec<&'p Func<'a>>, seen: &mut FxHashSet<usize>| {
                fs.is_empty() || fs.iter().any(|f| self.calls_out(owner, f.item, seen))
            };
        match &callee.kind {
            ExprKind::Type(_) => false,
            ExprKind::Ident(id) => {
                let name = id.as_str();
                if self.names_no_pointer(name) {
                    return false;
                }
                let own: Vec<&'p Func<'a>> = c
                    .funcs
                    .iter()
                    .chain(&c.overridden)
                    .filter(|f| f.name == name && f.params.len() == n)
                    .collect();
                if !own.is_empty() {
                    return through(c, own, seen);
                }
                let Some(lib) = self.prog.contract(FREE) else { return true };
                let fs = free.iter().filter(|f| f.name == name && f.params.len() == n).collect();
                through(lib, fs, seen)
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                if let ExprKind::Member(b2, un) = &base.peel_parens().kind
                    && let ExprKind::Ident(owner) = &b2.peel_parens().kind
                    && (m == "wrap" || m == "unwrap")
                    && self.prog.resolve_udvt(Some(c), Some(owner.as_str()), un.as_str()).is_some()
                {
                    return false;
                }
                if let ExprKind::Ident(b) = &base.kind {
                    let b = b.as_str();
                    if b == "abi" || self.prog.resolve_udvt(Some(c), None, b).is_some() {
                        return false;
                    }
                    if b == "super" {
                        let fs = c
                            .funcs
                            .iter()
                            .chain(&c.overridden)
                            .filter(|f| f.name == m && f.params.len() == n)
                            .collect();
                        return through(c, fs, seen);
                    }
                    if let Some(lib) =
                        self.prog.contract(b).filter(|k| k.kind == ast::ContractKind::Library)
                    {
                        let fs = lib
                            .funcs
                            .iter()
                            .filter(|f| f.name == m && f.params.len() == n)
                            .collect();
                        return through(lib, fs, seen);
                    }
                }
                if matches!(base.kind, ExprKind::Type(_)) && m == "concat" {
                    return false;
                }
                if external_name(m) {
                    return true;
                }
                if matches!(m, "push" | "pop") {
                    return false;
                }
                let cands = self.prog.using_fns(m, n);
                if cands.is_empty() {
                    return true;
                }
                cands.into_iter().any(|(lib, f)| self.calls_out(lib, f.item, seen))
            }
            _ => true,
        }
    }

    /// Whether deploying contract `cn` runs only its own code: its constructors (bases'
    /// included), their modifiers and arguments and the state variables' initializers make no
    /// outside call. Abstract contracts and interfaces never deploy.
    fn deploys_quietly(&self, cn: &str) -> bool {
        let Some(c) = self.prog.contract(cn) else { return false };
        if c.kind != ast::ContractKind::Contract {
            return false;
        }
        let mut seen = FxHashSet::default();
        let ctors = c
            .funcs
            .iter()
            .filter(|f| f.name == "constructor")
            .map(|f| f.item)
            .chain(c.base_ctors.iter().map(|(_, f)| *f));
        for item in ctors {
            if self.calls_out(c, item, &mut seen) {
                return false;
            }
        }
        let inits = c
            .state
            .iter()
            .filter_map(|s| s.init)
            .chain(c.base_args.values().flat_map(|a| a.exprs()));
        for e in inits {
            let mut out = false;
            walk::sub_exprs(e, &mut |x| out |= self.expr_calls_out(c, x, &mut seen));
            if out {
                return false;
            }
        }
        true
    }

    /// Records an address this VC just created with `cn`'s code, when that deployment runs
    /// only its own code.
    fn created(&mut self, addr: &str, cn: &str) {
        if self.deploys_quietly(cn) {
            self.known_code.push((addr.to_string(), cn.to_string()));
        }
        // A creation succeeds only at an address without code, and every address in
        // `__created` holds code for good: a new contract lands outside it, and joins it when C's
        // code can never remove itself. `addr` is 0 where the creation failed.
        let key = if self.env.contains_key("__created") { "__created" } else { "@host.__created" };
        let Some(set) = self.env.get(key).cloned() else { return };
        self.assume(&format!("(or (= {addr} 0) (not (select {} {addr})))", set.t));
        if self.keeps_code(cn) {
            let t = format!("(ite (= {addr} 0) {s} (store {s} {addr} true))", s = set.t);
            self.bind(key, set.ty.clone(), Var { ty: set.ty, t, len: None });
        }
    }

    /// Whether contract `cn`'s code can never remove itself or run other code in its place: no
    /// `selfdestruct`, `delegatecall` or `callcode` in it, its bases, or any library or free
    /// function (which it may run by delegatecall).
    fn keeps_code(&self, cn: &str) -> bool {
        let Some(c) = self.prog.contract(cn) else { return false };
        let libs = self
            .prog
            .contracts
            .iter()
            .filter(|k| k.kind == ast::ContractKind::Library)
            .flat_map(|k| k.funcs.iter().chain(&k.overridden).map(|f| f.item));
        let items: Vec<&'a ast::ItemFunction<'a>> = c
            .funcs
            .iter()
            .chain(&c.overridden)
            .map(|f| f.item)
            .chain(c.modifiers.values().copied())
            .chain(c.base_ctors.iter().map(|(_, f)| *f))
            .chain(libs)
            .collect();
        let mut bad = false;
        for item in items {
            for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
                walk::all_stmts(s, &mut |s| {
                    if let StmtKind::Assembly(a) = &s.kind {
                        bad |= yul::asm_destroys(&a.block);
                    }
                    walk::stmt_exprs(s, &mut |e| {
                        walk::sub_exprs(e, &mut |x| {
                            if let ExprKind::Call(callee, _) = &x.kind {
                                bad |= match &callee.peel_parens().kind {
                                    ExprKind::Ident(i) => i.as_str() == "selfdestruct",
                                    ExprKind::Member(_, m) => {
                                        matches!(m.as_str(), "delegatecall" | "callcode")
                                    }
                                    ExprKind::CallOptions(c, _) => {
                                        matches!(&c.kind, ExprKind::Member(_, m) if matches!(m.as_str(), "delegatecall" | "callcode"))
                                    }
                                    _ => false,
                                };
                            }
                        })
                    });
                });
            }
        }
        !bad
    }

    /// The function a high-level call of `m` with `argc` arguments on `target` runs, when
    /// `target` is proved (on this path) to be an address this VC created with known code and
    /// that function runs no outside code: such a call cannot reenter this contract. An address
    /// whose creation failed holds no code, which runs nothing either.
    fn quiet_target(&mut self, target: &str, m: &str, want: Option<&'p Func<'a>>) -> bool {
        let known = self.known_code.clone();
        let guard = self.guard.clone();
        for (addr, cn) in known {
            if !matches!(self.smt.check(&guard, &format!("(= {target} {addr})"), &[]), Res::Unsat) {
                continue;
            }
            let Some(c) = self.prog.contract(&cn) else { return false };
            let fs: Vec<&'p Func<'a>> = c
                .funcs
                .iter()
                .filter(|f| {
                    f.name == m
                        && f.is_entry()
                        && want.is_none_or(|w| {
                            w.params.iter().map(|p| &p.1).eq(f.params.iter().map(|p| &p.1))
                        })
                })
                .collect();
            let [f] = fs[..] else { return false };
            return !self.calls_out(c, f.item, &mut FxHashSet::default());
        }
        false
    }

    /// An enum variable assembly may have set to a raw word must hold one of its variants where
    /// Solidity reads it or returns it: the model (and a compiler's cleanup) assumes it does. A
    /// read in a spec sees the raw word.
    fn check_raw_enum(&mut self, n: &str, span: Span) -> R<()> {
        if self.spec || !self.raw_enums.contains(n) {
            return Ok(());
        }
        let Some(v) = self.env.get(n).cloned() else { return Ok(()) };
        let Ty::Enum(en, _) = &v.ty else { return Ok(()) };
        let r = v.ty.range(&v.t).unwrap();
        let why = format!(
            "`{n}`, set in assembly, may hold a word outside enum `{en}` where Solidity uses it"
        );
        self.must_hold(&r, &why, span)
    }

    // ---------------------------------------------------------------- SMT helpers
    fn fresh(&mut self, base: &str) -> String {
        self.n += 1;
        let base: String =
            base.chars().map(|c| if c == '|' || c == '\\' { '_' } else { c }).collect();
        format!("|{base}@{}|", self.n)
    }
    fn def(&mut self, base: &str, sort: &str, term: &str) -> String {
        // inside a quantified spec a term may mention binder symbols: it cannot be named
        if is_atom(term) || !self.bound.is_empty() {
            return term.to_string();
        }
        let x = self.fresh(base);
        self.smt.send(&format!("(declare-const {x} {sort})\n(assert (= {x} {term}))\n"));
        if term.len() < 20_000 {
            self.all_defs.insert(x.clone(), term.to_string());
        }
        if sort == "Int" {
            if term.len() < 4000 {
                self.defs.insert(x.clone(), term.to_string());
            }
            if let Some(r) = crate::interval::interval(term, &self.ranges) {
                self.ranges.insert(x.clone(), r);
            }
        }
        x
    }
    /// Bitvector view of an Int term. A variable whose range fits n bits gets a bitvector twin
    /// (x = bv2nat x#bv), declared once, so bitwise reasoning stays in bitvectors: solvers prove
    /// bit tricks on twins that they cannot on int2bv of an integer.
    fn bv_term(&mut self, t: &str, n: u32) -> String {
        let mut pending = vec![];
        let out = bv_view(t, n, &self.defs, &self.ranges, &mut self.declared_funs, &mut pending, 0);
        for p in pending {
            self.smt.send(&p);
        }
        out
    }
    fn iv(&self, t: &str) -> Option<crate::interval::Interval> {
        crate::interval::interval(t, &self.ranges)
    }
    /// `wrap`, unless the interval analysis shows the value is already in range.
    fn wrapr(&self, ty: &Ty, t: &str, lo: &BigInt, hi: &BigInt) -> String {
        if let Some((l, h)) = self.iv(t)
            && &l >= lo
            && &h <= hi
        {
            return t.to_string();
        }
        wrap(ty, t, lo, hi)
    }
    fn decl(&mut self, base: &str, ty: &Ty) -> String {
        let x = self.fresh(base);
        self.smt.send(&format!("(declare-const {x} {})\n", ty.sort()));
        // typing hint for bvlower: innermost element range of a mapping / array
        let mut inner = ty;
        while let Ty::Map(_, v) | Ty::Arr(v, _) = inner {
            inner = v;
        }
        if inner != ty
            && let Some((lo, hi)) = inner.bounds()
        {
            self.smt.send(&format!(";@elem {x} {lo} {hi}\n"));
        }
        if let Some(r) = ty.range(&x) {
            self.smt.send(&format!("(assert {r})\n"));
        }
        if let Some(b) = ty.bounds() {
            self.ranges.insert(x.clone(), b);
        }
        x
    }
    /// The length of an array value whose length we do not track: its size when the type is
    /// a fixed-size array, otherwise an unknown length (never 0, which would make every index
    /// out of bounds and its path vacuous).
    fn arr_len(&mut self, ty: &Ty) -> String {
        match ty.fixed_len() {
            Some(n) => n.to_string(),
            None => self.decl("len", &Ty::Uint(256)),
        }
    }
    fn fresh_var(&mut self, base: &str, ty: &Ty) -> Var {
        let t = self.decl(base, ty);
        let len = if let Ty::Arr(_, n) = ty {
            Some(match n {
                Some(n) => n.to_string(),
                None => self.decl(&format!("{base}.length"), &Ty::Uint(256)),
            })
        } else {
            None
        };
        Var { ty: ty.clone(), t, len }
    }
    /// Havocs `env_key` in `self.env`. When `fields` lists a strict subset of a struct's fields,
    /// only those fields are havocked and untouched fields keep their pre-state values.
    pub(super) fn havoc_var(
        &mut self,
        env_key: &str,
        base_name: &str,
        fields: Option<&BTreeSet<String>>,
    ) {
        let Some(cur) = self.env.get(env_key).cloned() else { return };
        if let Some(mod_fields) = fields
            && let Ty::Struct(sn) = &cur.ty
            && let Some(sfields) = self.prog.struct_fields(sn).cloned()
            && !sfields.is_empty()
            && mod_fields.iter().all(|f| sfields.iter().any(|(sf, _)| sf == f))
            && !sfields.iter().all(|(f, _)| mod_fields.contains(f))
        {
            if mod_fields.is_empty() {
                return;
            }
            let mut args = Vec::with_capacity(sfields.len());
            let mut lens = vec![];
            for (f, fty) in &sfields {
                if mod_fields.contains(f) {
                    let fv = self.fresh_var(&format!("{base_name}.{f}"), fty);
                    if matches!(fty, Ty::Arr(_, None)) {
                        lens.push(fv.len.unwrap_or_else(|| self.decl("len", &Ty::Uint(256))));
                    }
                    args.push(fv.t);
                } else {
                    args.push(format!("(|{sn}.{f}| {})", cur.t));
                    if matches!(fty, Ty::Arr(_, None)) {
                        lens.push(format!("(|{sn}.{f}.length| {})", cur.t));
                    }
                }
            }
            args.extend(lens);
            let mk = format!("(|mk.{sn}| {})", args.join(" "));
            let t = self.def(base_name, &cur.ty.sort(), &mk);
            self.env.insert(env_key.to_string(), Var { ty: cur.ty, t, len: None });
            return;
        }
        let v = self.fresh_var(base_name, &cur.ty);
        self.env.insert(env_key.to_string(), v);
    }
    fn zero_var(&self, ty: &Ty) -> Var {
        Var {
            ty: ty.clone(),
            t: ty.zero(),
            len: if let Ty::Arr(_, n) = ty { Some(n.unwrap_or(0).to_string()) } else { None },
        }
    }
    /// Typing hint for bvlower: the Int results of `name` lie in `ty`'s range.
    fn ret_bound(&mut self, name: &str, ty: &Ty) {
        if let Some((lo, hi)) = ty.bounds()
            && self.declared_funs.insert(format!("{name}/ret"))
        {
            self.smt.send(&format!(";@ret {name} {lo} {hi}\n"));
        }
    }
    fn declare_fun(&mut self, name: &str, arity: usize, ret: &str) {
        if self.declared_funs.insert(format!("{name}/{arity}")) {
            let args = vec!["Int"; arity].join(" ");
            self.smt.send(&format!("(declare-fun {name} ({args}) {ret})\n"));
        }
    }
    /// Collision resistance of a hash, as injectivity per arity (the usual verifier assumption):
    /// an inverse per argument. A term free of quantifier binders gets ground facts
    /// `(= (f_inv_i app) arg_i)`, which give injectivity among every term of the query without a
    /// quantifier (one stops the solver from building models, so every satisfiable side query
    /// ran to its timeout). A term that mentions binders, whose instances the solver makes,
    /// keeps the quantified axiom.
    fn injective(&mut self, f: &str, args: &[String]) {
        let arity = args.len();
        if arity == 0 {
            return;
        }
        let inv = |i: usize| format!("{f}_inv{arity}_{i}");
        if self.declared_funs.insert(format!("{f}/{arity}/inv")) {
            let mut s = String::new();
            for i in 0..arity {
                s.push_str(&format!(
                    "(declare-fun {} (Int) Int)
",
                    inv(i)
                ));
            }
            self.smt.send(&s);
        }
        let app = format!("({f} {})", args.join(" "));
        // binder symbols are `|name!k|`
        let closed = self.bound.is_empty() || !app.contains('!');
        if closed {
            if self.declared_funs.insert(format!("{app}/inj")) {
                let mut s = String::new();
                for (i, a) in args.iter().enumerate() {
                    s.push_str(&format!(
                        "(assert (= ({} {app}) {a}))
",
                        inv(i)
                    ));
                }
                self.smt.send(&s);
            }
            return;
        }
        if !self.declared_funs.insert(format!("{f}/{arity}/inj")) {
            return;
        }
        let xs: Vec<String> = (0..arity).map(|i| format!("x{i}")).collect();
        let binders: Vec<String> = xs.iter().map(|x| format!("({x} Int)")).collect();
        let papp = format!("({f} {})", xs.join(" "));
        let mut s = String::new();
        for (i, x) in xs.iter().enumerate() {
            s.push_str(&format!(
                "(assert (forall ({}) (! (= ({} {papp}) {x}) :pattern ({papp}))))
",
                binders.join(" "),
                inv(i)
            ));
        }
        self.smt.send(&s);
    }

    /// |pow2| e = 2^e for 0 <= e < 256, and 2^256 for e >= 256 (only reached as an exponent or
    /// shift amount, where 2^256 makes the wrapped or checked result exact). Negative e cannot
    /// occur: exponents and shift amounts are unsigned.
    fn ensure_pow2(&mut self) {
        if !self.declared_funs.insert("|pow2|".into()) {
            return;
        }
        let mut t = num(&pow2(256));
        for k in (0..256u32).rev() {
            t = format!("(ite (= e {k}) {} {t})", num(&pow2(k)));
        }
        self.smt.send(&format!(
            "(define-fun |pow2| ((e Int)) Int {t})
"
        ));
    }

    /// Exact powers of 10 that fit in `uint256` (`10^0`..`10^77`; `10^77 < 2^256 < 10^78`).
    fn ensure_pow10(&mut self) {
        if !self.declared_funs.insert("|pow10|".into()) {
            return;
        }
        let ten = BigInt::from(10u32);
        let mut t = num(&pow2(256));
        for k in (0..78u32).rev() {
            t = format!("(ite (= e {k}) {} {t})", num(&ten.pow(k)));
        }
        self.smt.send(&format!("(define-fun |pow10| ((e Int)) Int {t})\n"));
    }

    /// The type range of a value read from an array, a mapping or a struct. A value held on a
    /// feasible path is in range, but the term read may be one a write built under a path
    /// condition (checked arithmetic is in range only where it didn't revert), so the fact holds
    /// on the reading path only, not as a global axiom.
    fn read_range(&mut self, r: &str) {
        if self.guard == "false" {
            return;
        }
        self.smt.send(&format!("(assert (=> {} {r}))\n", self.guard));
    }

    fn assume(&mut self, phi: &str) {
        if phi == "true" || self.guard == "false" {
            return;
        }
        // Inside a quantifier body, `phi` or `spec_cond` may name bound variables that are not in
        // scope in top-level `self.guard`.
        if self.spec && !self.bound.is_empty() {
            return;
        }
        // A quantified fact goes behind an activation symbol, asserted one way only: queries
        // switch it on with |qon|, and a grounded query replaces it by its instances.
        let mut phi = phi.to_string();
        if self.spec && !self.spec_cond.is_empty() {
            phi = format!("(=> (and true {}) {phi})", self.spec_cond.join(" "));
        }
        if self.smt.qon
            && self.bound.is_empty()
            && phi.contains("(forall")
            && let Some(sx) = ground::parse1(&phi)
        {
            let q = self.fresh("q");
            self.smt
                .send(&format!("(declare-const {q} Bool)\n(assert (=> (and |qon| {q}) {phi}))\n"));
            self.qfacts.insert(q.clone(), sx);
            phi = q;
        }
        let g = format!("(and {} {phi})", self.guard);
        self.guard = self.def("g", "Bool", &g);
    }
    fn check(&mut self, phi: &str, kind: &str, span: Span, spec: Option<&Spec<'a>>) {
        // A trial run of inference only learns which candidates survive.
        if self.trial > 0 {
            return;
        }
        self.checks += 1;
        let role = Role::Obligation {
            kind: kind.into(),
            span,
            spec: spec.map(|s| (s.text.clone(), s.span)),
        };
        if self.guard == "false" || phi == "true" {
            let why = if phi == "true" { "the goal is true" } else { "the guard is false" };
            let guard = self.guard.clone();
            self.smt.settled(&guard, phi, role, why);
            return;
        }
        let guard = self.guard.clone();
        // The grounded query proves nearly every obligation it proves within a few seconds
        // (take: 588 of 593 under 3 s), while one it cannot prove costs its whole budget: it
        // first gets GROUND_FIRST_MS, and the rest of its budget only after the full query
        // left the obligation unknown.
        let ms = (self.smt.timeout_ms() / 6).clamp(500, 10_000);
        let first = ms.min(GROUND_FIRST_MS);
        let refuted = match self.ground_query(&guard, phi, first, true) {
            Ground::Proved => {
                self.smt.settled(&guard, phi, role, "proved by a grounded query");
                return;
            }
            Ground::Refuted(cex) => Some(cex),
            Ground::Open => None,
        };
        if let Some(cex) = refuted {
            self.failed_goals.push((guard, phi.to_string()));
            self.fails.push(Failure {
                kind: kind.into(),
                span,
                spec: spec.map(|s| (s.text.clone(), s.span)),
                cex,
                note: None,
            });
            return;
        }
        let cex = self.cex_terms.clone();
        let parent = self.smt.next_query();
        self.smt.role = Some(role);
        let nonlinear = self.nonlinear(phi);
        self.smt.early_race = nonlinear;
        // While the race runs, the grounded query gets the rest of its budget on the main z3.
        let res = match self.smt.check_begin(&guard, phi, &cex) {
            Ok(r) => r,
            Err(mut p) => {
                // a race that has proved the goal already needs no second grounded try
                let again = if first < ms && !self.smt.race_proved(&mut p) {
                    self.smt.watch(&mut p);
                    let g = self.ground_query(&guard, phi, ms, true);
                    self.smt.unwatch(&mut p);
                    g
                } else {
                    Ground::Open
                };
                match again {
                    Ground::Proved => {
                        self.smt.check_abort(p);
                        let role = Role::Obligation {
                            kind: kind.into(),
                            span,
                            spec: spec.map(|s| (s.text.clone(), s.span)),
                        };
                        self.smt.settled(&guard, phi, role, "proved by a grounded query");
                        return;
                    }
                    Ground::Refuted(cex) => {
                        self.smt.check_abort(p);
                        self.failed_goals.push((guard, phi.to_string()));
                        self.fails.push(Failure {
                            kind: kind.into(),
                            span,
                            spec: spec.map(|s| (s.text.clone(), s.span)),
                            cex,
                            note: None,
                        });
                        return;
                    }
                    Ground::Open => self.smt.check_end(p),
                }
            }
        };
        let (cex, note) = match res {
            Res::Unsat => return,
            Res::Sat(cex) => (cex, None),
            Res::Unknown(why) => {
                // Case split on the branch conditions seen so far: each case is a smaller query,
                // and together the cases cover every path, so proving all of them proves phi.
                // Bounded by sub-check count and by wall time (the per-query timeout), so a
                // hopeless query costs a bounded amount and the rest of the file still runs.
                let mut budget = 12usize;
                let wide = std::env::var("SOLAR_VERIFY_SPLIT").as_deref() == Ok("wide");
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_millis(
                        if wide { 2 } else { 1 } * self.smt.timeout_ms(),
                    );
                if !self.splits.is_empty()
                    && self.split_prove(&guard, phi, nonlinear, 0, &mut budget, deadline, parent)
                {
                    self.split_wins += 1;
                    self.smt.split(parent);
                    return;
                }
                (vec![], Some(format!("solver returned {why}")))
            }
        };
        self.failed_goals.push((guard, phi.to_string()));
        self.fails.push(Failure {
            kind: kind.into(),
            span,
            spec: spec.map(|s| (s.text.clone(), s.span)),
            cex,
            note,
        });
    }
    /// Whether the grounded weakening of the query (see `ground`) is unsat within `ms`, which
    /// proves `goal` under `guard`.
    pub(super) fn ground_proves(&mut self, guard: &str, goal: &str, ms: u64) -> bool {
        matches!(self.ground_query(guard, goal, ms, false), Ground::Proved)
    }

    /// The grounded query of `goal` under `guard`: proved when its quantifier-free weakening is
    /// unsat. With `refute`, a model of the weakening is checked against every quantified fact it
    /// switches on (model-based instantiation): a fact the model violates is instantiated at the
    /// violating keys and the query asked again, and a model that satisfies all of them is a
    /// counterexample to the query with the quantifiers.
    pub(super) fn ground_query(
        &mut self,
        guard: &str,
        goal: &str,
        ms: u64,
        refute: bool,
    ) -> Ground {
        if self.qfacts.is_empty() || guard == "false" {
            return Ground::Open;
        }
        let facts = ground::path_facts(guard, &self.all_defs, &self.qfacts);
        if facts.is_empty() {
            return Ground::Open;
        }
        let Some(g0) = ground::parse1(goal) else { return Ground::Open };
        let bound_free = |idx: ground::Indices| -> ground::Indices {
            idx.into_iter()
                .map(|(k, v)| (k, v.into_iter().filter(|t| !t.contains('!')).collect()))
                .collect()
        };
        let idx0 = bound_free(ground::indices(&g0, &self.all_defs, 200_000));
        let mut n = self.n;
        let mut decls = vec![];
        let g1 = ground::skolemize(&g0, &idx0, &mut |sort| {
            n += 1;
            let c = format!("|sk@{n}|");
            decls.push(format!("(declare-const {c} {sort})\n"));
            c
        });
        self.n = n;
        let Some(g1) = g1 else { return Ground::Open };
        let idx = bound_free(ground::indices(&g1, &self.all_defs, 200_000));
        let mut parts = vec![guard.to_string()];
        for q in &facts {
            let w = ground::weaken(&self.qfacts[q], true, &idx);
            if w.as_atom() != Some("true") {
                parts.push(format!("(=> {q} {w})"));
            }
        }
        for d in decls {
            self.smt.send(&d);
        }
        let goal = g1.to_string();
        if std::env::var_os("SOLAR_VERIFY_DEBUG_GROUND").is_some() {
            eprintln!(
                "ground: goal {goal}\n  {} facts on the path, {} grounded; indices {:?}\n  {}",
                facts.len(),
                parts.len() - 1,
                idx,
                parts[1..].join("\n  ")
            );
        }
        if !refute || std::env::var("SOLAR_VERIFY_REFUTE").as_deref() == Ok("off") {
            let g = format!("(and {})", parts.join(" "));
            return if matches!(self.smt.check_ground(&g, &goal, ms), Res::Unsat) {
                Ground::Proved
            } else {
                Ground::Open
            };
        }
        self.refine(parts, &goal, &idx, ms)
    }

    /// The model-based instantiation loop of `ground_query`.
    fn refine(
        &mut self,
        mut parts: Vec<String>,
        goal: &str,
        idx: &ground::Indices,
        ms: u64,
    ) -> Ground {
        use crate::sexp::Sexp;
        let debug = std::env::var_os("SOLAR_VERIFY_DEBUG_GROUND").is_some();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3 * ms);
        let mut facts: Vec<(String, Sexp)> =
            self.qfacts.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        facts.sort_by(|a, b| a.0.cmp(&b.0));
        let names: Vec<String> = facts.iter().map(|(q, _)| q.clone()).collect();
        let mut terms: Vec<String> = idx.values().flatten().cloned().collect();
        terms.sort();
        terms.dedup();
        terms.truncate(200);
        let mut seen: FxHashSet<String> = parts.iter().cloned().collect();
        let mut mbqi = false;
        let mut whole_in: FxHashSet<usize> = FxHashSet::default();
        // facts instantiated at a value no term of the query has
        let mut at_values: FxHashSet<usize> = FxHashSet::default();
        // facts in the query as their frame strengthening (`ground::frame_strengthening`): a
        // model then satisfies them, but unsat proves nothing
        let mut strong: Vec<(usize, String)> = vec![];
        // indices reached from both goal and guard, computed lazily for frame strengthening
        let mut frame_idx: Option<ground::Indices> = None;
        let mut round = 0;
        while round < 8 {
            let left =
                deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as u64;
            // a race on the same obligation has proved it meanwhile (`Smt::watch`)
            if (round > 0 && left < 300) || self.smt.watch_proved() {
                return Ground::Open;
            }
            let g = format!("(and {})", parts.join(" "));
            // MBQI on a grounded query either finds a model at once or not at all: a short
            // budget, so a true obligation the grounded query cannot prove loses little
            let t = if round == 0 && !mbqi { ms } else { ms.min(2500).min(left.max(300)) };
            match self.smt.open_model(&g, goal, t, mbqi) {
                // too strong: the facts join the query whole instead
                Some(true) if !strong.is_empty() => {
                    let drop: FxHashSet<String> = strong.iter().map(|(_, p)| p.clone()).collect();
                    parts.retain(|p| !drop.contains(p));
                    for (k, _) in std::mem::take(&mut strong) {
                        let (q, phi) = &facts[k];
                        let part = format!("(=> {q} {phi})");
                        if seen.insert(part.clone()) {
                            parts.push(part);
                            whole_in.insert(k);
                        }
                    }
                    mbqi = true;
                    round += 1;
                    continue;
                }
                Some(true) => return Ground::Proved,
                // E-matching saturated (the quantified facts stay asserted behind |qon|, and
                // lemma axioms keep their quantifiers): ask again with MBQI, which can build a
                // model of them
                None if !mbqi => {
                    mbqi = true;
                    continue;
                }
                None => return Ground::Open,
                Some(false) => {}
            }
            round += 1;
            // In the model's scope: the quantified facts switched on that it violates, and for
            // each violated universal statement, the query's index terms where it is false.
            // a fact asserted in a scope since closed (an inference trial) is not in the
            // solver: its switch is not declared, and it constrains nothing
            let on = match self.smt.model_values(&names) {
                Some(v) => v,
                None => names
                    .iter()
                    .map(|n| {
                        self.smt
                            .model_values(std::slice::from_ref(n))
                            .and_then(|v| v.into_iter().next())
                            .unwrap_or_else(|| "false".into())
                    })
                    .collect(),
            };
            // a fact the model cannot be shown to satisfy or violate
            let mut undecided = on.len() != names.len();
            // (fact, path to the universal statement, its residual in the model)
            let mut residuals: Vec<(usize, Vec<usize>, Sexp)> = vec![];
            // instances at index terms, as (fact, path, binder terms)
            let mut found: Vec<(usize, Vec<usize>, Vec<Sexp>)> = vec![];
            let mut evals = 0usize;
            for (k, (_, phi)) in facts.iter().enumerate() {
                // a fact in the query whole holds in the model: z3 answers sat over
                // quantifiers only for a model its instantiation checked
                if undecided || on[k] != "true" || whole_in.contains(&k) {
                    continue;
                }
                let whole = self.smt.model_eval(&phi.to_string());
                if whole.as_ref().and_then(|w| w.as_atom()) == Some("true") {
                    continue;
                }
                let paths = ground::outer_foralls(phi);
                // its quantifiers must all be universal statements the loop can instantiate
                let rest = ground::only_forall(phi, &paths, usize::MAX);
                if whole.is_none() || ground::has_quant(&rest) {
                    undecided = true;
                    break;
                }
                for j in 0..paths.len() {
                    let part = ground::only_forall(phi, &paths, j);
                    let r = match self.smt.model_eval(&part.to_string()) {
                        Some(r) if r.as_atom() == Some("true") => continue,
                        Some(r) => r,
                        None => {
                            undecided = true;
                            continue;
                        }
                    };
                    let Some((binders, body)) =
                        ground::node_at(phi, &paths[j]).and_then(ground::forall_parts)
                    else {
                        undecided = true;
                        continue;
                    };
                    let cands = ground::candidates(body, &binders, idx);
                    let per: Vec<Vec<String>> = binders
                        .iter()
                        .enumerate()
                        .map(|(b, (_, sort))| match () {
                            _ if sort != "Int" => vec![],
                            _ if !cands[b].is_empty() => cands[b].clone(),
                            _ => terms.iter().take(8).cloned().collect(),
                        })
                        .collect();
                    let n: usize = per.iter().map(Vec::len).product();
                    let mut hits = 0;
                    if n > 0 && n <= 64 {
                        let mut pick = vec![0usize; per.len()];
                        'combos: loop {
                            if evals >= 400 || hits >= 4 {
                                break;
                            }
                            let to: Vec<Sexp> = per
                                .iter()
                                .zip(&pick)
                                .map(|(c, &i)| {
                                    ground::parse1(&c[i])
                                        .unwrap_or_else(|| Sexp::Atom(c[i].clone()))
                                })
                                .collect();
                            let inst = ground::replace_at(
                                &part,
                                &paths[j],
                                ground::instantiate(body, &binders, &to),
                            );
                            evals += 1;
                            if self
                                .smt
                                .model_eval(&inst.to_string())
                                .and_then(|v| v.as_atom().map(String::from))
                                .as_deref()
                                == Some("false")
                            {
                                found.push((k, paths[j].clone(), to));
                                hits += 1;
                            }
                            let mut b = 0;
                            loop {
                                if b == pick.len() {
                                    break 'combos;
                                }
                                pick[b] += 1;
                                if pick[b] < per[b].len() {
                                    break;
                                }
                                pick[b] = 0;
                                b += 1;
                            }
                        }
                    }
                    if hits == 0 {
                        residuals.push((k, paths[j].clone(), r));
                    }
                }
            }
            let cex = if !undecided && found.is_empty() {
                let cex = self.cex_terms.clone();
                self.smt.model_cex(&cex)
            } else {
                vec![]
            };
            let tvals = self.smt.model_values(&terms).unwrap_or_default();
            self.smt.close_model();
            // the residuals over the model's values, decided by a fresh solver: a statement
            // that holds there is satisfied, one that does not gives its violating values
            let answers = if residuals.is_empty() || !found.is_empty() || undecided {
                vec![Residual::Unknown; residuals.len()]
            } else {
                decide_residuals(&self.dt_decls, &residuals, left.clamp(1000, 10_000))
            };
            if debug {
                eprintln!(
                    "refine: round {round}: {} instances at index terms, residuals {answers:?}, undecided {undecided}",
                    found.len(),
                );
            }
            if !undecided
                && found.is_empty()
                && answers.iter().all(|a| matches!(a, Residual::Holds))
            {
                return Ground::Refuted(cex);
            }
            let mut added = false;
            let mut whole = vec![];
            for ((k, path, _), ans) in residuals.iter().zip(&answers) {
                match ans {
                    Residual::Holds => {}
                    Residual::Witness(wit) => {
                        let Some((binders, _)) =
                            ground::node_at(&facts[*k].1, path).and_then(ground::forall_parts)
                        else {
                            continue;
                        };
                        let mut to = vec![];
                        for (name, sort) in &binders {
                            let v = wit
                                .iter()
                                .find(|(n, _)| n.trim_matches('|') == name.trim_matches('|'))
                                .map(|(_, v)| v.clone());
                            let term = match v {
                                // a term of the query with the witness's value, else the value
                                Some(v) => terms
                                    .iter()
                                    .zip(&tvals)
                                    .find(|(_, tv)| **tv == v)
                                    .map(|(t, _)| t.clone())
                                    .unwrap_or(v),
                                None if sort == "Int" => "0".into(),
                                None if sort == "Bool" => "false".into(),
                                None => break,
                            };
                            to.push(
                                ground::parse1(&term).unwrap_or_else(|| Sexp::Atom(term.clone())),
                            );
                        }
                        // a statement violated at a fresh value again: the model keeps
                        // moving its violation to new keys, which instances never end
                        let fresh = to.iter().any(|t| !terms.contains(&t.to_string()));
                        let again = fresh && !at_values.insert(*k);
                        if to.len() == binders.len() && !again {
                            found.push((*k, path.clone(), to));
                        } else if again && !strong.iter().any(|(j, _)| j == k) {
                            let fidx = frame_idx.get_or_insert_with(|| {
                                let mut m = idx.clone();
                                if let Some(gs) = ground::parse1(&parts[0]) {
                                    for (key, vs) in ground::indices(&gs, &self.all_defs, 50_000) {
                                        let entry = m.entry(key).or_default();
                                        for t in vs {
                                            if !t.contains('!') && !entry.contains(&t) {
                                                entry.push(t);
                                            }
                                        }
                                    }
                                }
                                m
                            });
                            if let Some(st) = ground::node_at(&facts[*k].1, path)
                                .and_then(ground::forall_parts)
                                .and_then(|(b, body)| ground::frame_strengthening(&b, body, fidx))
                            {
                                // a frame condition over a havocked array: its strengthening
                                // gives z3 a model that satisfies it at every key
                                let (q, phi) = &facts[*k];
                                let w =
                                    ground::weaken(&ground::replace_at(phi, path, st), true, idx);
                                let part = format!("(=> {q} {w})");
                                if seen.insert(part.clone()) {
                                    parts.push(part.clone());
                                    strong.push((*k, part));
                                    added = true;
                                } else {
                                    whole.push(*k);
                                }
                            } else {
                                whole.push(*k);
                            }
                        } else {
                            whole.push(*k);
                        }
                    }
                    Residual::Unknown => whole.push(*k),
                }
            }
            for (k, path, to) in found {
                let (q, phi) = &facts[k];
                let Some((binders, body)) =
                    ground::node_at(phi, &path).and_then(ground::forall_parts)
                else {
                    continue;
                };
                let inst = ground::replace_at(phi, &path, ground::instantiate(body, &binders, &to));
                let w = ground::weaken(&inst, true, idx);
                let part = format!("(=> {q} {w})");
                if seen.insert(part.clone()) {
                    parts.push(part);
                    added = true;
                } else {
                    whole.push(k);
                }
            }
            // a statement no instance settles joins the query whole: z3's own model-based
            // instantiation then handles it, with the few facts that need it rather than all
            for k in whole {
                let (q, phi) = &facts[k];
                let part = format!("(=> {q} {phi})");
                if seen.insert(part.clone()) {
                    parts.push(part);
                    whole_in.insert(k);
                    added = true;
                    mbqi = true;
                }
            }
            if !added {
                return Ground::Open;
            }
        }
        Ground::Open
    }
    /// Whether `goal` multiplies two non-constant terms or divides by one, itself or in a
    /// definition it reaches (bounded): such goals race the bitvector lowering early.
    pub(super) fn nonlinear(&self, goal: &str) -> bool {
        use crate::sexp::Sexp;
        let Some(g) = ground::parse1(goal) else { return false };
        let numeral = |s: &Sexp| {
            s.as_atom().is_some_and(|a| a.bytes().all(|b| b.is_ascii_digit()))
                || (s.head() == Some("-")
                    && s.as_list().is_some_and(|l| {
                        l.len() == 2
                            && l[1].as_atom().is_some_and(|a| a.bytes().all(|b| b.is_ascii_digit()))
                    }))
        };
        let mut stack = vec![g];
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut budget = 20_000usize;
        while let Some(t) = stack.pop() {
            if budget == 0 {
                return false;
            }
            budget -= 1;
            match &t {
                Sexp::Atom(a) => {
                    if let Some(d) = self.all_defs.get(a)
                        && seen.insert(a.clone())
                        && let Some(d) = ground::parse1(d)
                    {
                        stack.push(d);
                    }
                }
                Sexp::List(items) => {
                    let args = items.get(1..).unwrap_or(&[]);
                    match t.head() {
                        Some("*") if args.iter().filter(|x| !numeral(x)).count() >= 2 => {
                            return true;
                        }
                        Some("div" | "mod") if args.get(1).is_some_and(|d| !numeral(d)) => {
                            return true;
                        }
                        _ => {}
                    }
                    stack.extend(items.iter().cloned());
                }
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn split_prove(
        &mut self,
        guard: &str,
        phi: &str,
        nonlinear: bool,
        i: usize,
        budget: &mut usize,
        deadline: std::time::Instant,
        parent: usize,
    ) -> bool {
        if i >= self.splits.len() || *budget == 0 || std::time::Instant::now() >= deadline {
            return false;
        }
        let c = self.splits[i].clone();
        let wide = std::env::var("SOLAR_VERIFY_SPLIT").as_deref() == Ok("wide");
        let sub = (self.smt.timeout_ms() / if wide { 3 } else { 4 }).max(2000);
        for lit in [c.clone(), format!("(not {c})")] {
            let left =
                deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as u64;
            if *budget == 0 || left < 500 {
                return false;
            }
            *budget -= 1;
            let g = format!("(and {guard} {lit})");
            self.smt.role = Some(Role::Split { parent });
            self.smt.early_race = nonlinear;
            let r = self.smt.check_with_timeout(&g, phi, sub.min(left));
            if !matches!(r, Res::Unsat)
                && (matches!(r, Res::Sat(_))
                    || !self.split_prove(&g, phi, nonlinear, i + 1, budget, deadline, parent))
            {
                return false;
            }
        }
        true
    }
    /// The contract invariants owed at one point, checked together: their conjunction in one
    /// query (z3 alone, bounded), and one query per invariant only where that does not prove
    /// it, so a passing check point costs one query rather than one per invariant.
    fn check_invs(&mut self, items: Vec<(String, &'p Spec<'a>)>, kind: &str, span: Span) {
        let open: Vec<&(String, &'p Spec<'a>)> =
            items.iter().filter(|(t, _)| !self.inv_entry.contains(t) && t != "true").collect();
        if self.trial == 0 && self.guard != "false" && open.len() >= 2 && !self.smt.recording() {
            let all = format!(
                "(and {})",
                open.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(" ")
            );
            let guard = self.guard.clone();
            let ms = (self.smt.timeout_ms() / 2).min(10_000);
            let gms = (self.smt.timeout_ms() / 6).clamp(500, GROUND_FIRST_MS);
            let proved = match self.ground_query(&guard, &all, gms, true) {
                Ground::Proved => true,
                // one of them fails: each is asked on its own below
                Ground::Refuted(_) => false,
                Ground::Open => {
                    self.smt.role = Some(Role::Side);
                    matches!(self.smt.check_quick(&guard, &all, ms), Res::Unsat)
                }
            };
            if proved {
                for (t, inv) in &items {
                    self.checks += 1;
                    let role = Role::Obligation {
                        kind: kind.into(),
                        span,
                        spec: Some((inv.text.clone(), inv.span)),
                    };
                    self.smt.settled(
                        &guard,
                        t,
                        role,
                        "proved with the other invariants in one query",
                    );
                }
                return;
            }
        }
        for (t, inv) in items {
            self.check_inv(&t, kind, span, inv);
        }
    }

    fn check_inv(&mut self, t: &str, kind: &str, span: Span, inv: &'p Spec<'a>) {
        if self.inv_entry.contains(t) {
            self.checks += 1;
            let role = Role::Obligation {
                kind: kind.into(),
                span,
                spec: Some((inv.text.clone(), inv.span)),
            };
            let guard = self.guard.clone();
            self.smt.settled(&guard, t, role, "assumed at entry, over unchanged state");
            return;
        }
        self.check(t, kind, span, Some(inv));
    }
    /// `@custom:check P`: the claim runs as a require (`--instrument`), so a path where it is
    /// false reverts and every later step may use it. If the solver proves it here anyway, say
    /// so: the runtime check can become a proof.
    fn runtime_check(&mut self, sp: &Spec<'a>) -> R<()> {
        let v = self.eval_spec(sp.expr)?;
        self.checks += 1;
        if self.guard != "false" && v.t != "true" {
            let guard = self.guard.clone();
            self.smt.role = Some(Role::Advisory);
            if matches!(self.smt.check(&guard, &v.t, &[]), Res::Unsat) {
                let w = format!(
                    "note: `@custom:check {}` is proved here: it can become an @custom:assert (statement) or @custom:requires (function), with no runtime check",
                    sp.text
                );
                if !self.warnings.contains(&w) {
                    self.warnings.push(w);
                }
            }
        }
        self.reverts_if(&format!("(not {})", v.t));
        self.assume(&v.t);
        Ok(())
    }

    fn iface_env(&mut self, f: &'p Func<'a>, args: &[Val], rets: &[Val]) -> (Env, Vec<String>) {
        let saved = std::mem::take(&mut self.env);
        for k in ["this", "block.timestamp"] {
            if let Some(v) = saved.get(k) {
                self.env.insert(k.to_string(), v.clone());
            }
        }
        // in the callee, msg.sender is the calling contract
        if let Some(v) = saved.get("this") {
            self.env.insert("msg.sender".to_string(), v.clone());
        }
        for ((n, ty), a) in f.params.iter().zip(args) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t.clone(), len: a.len.clone() });
        }
        for ((n, ty), a) in f.rets.iter().zip(rets) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t.clone(), len: a.len.clone() });
        }
        let r = std::mem::replace(&mut self.rets, f.rets.iter().map(|(n, _)| n.clone()).collect());
        (saved, r)
    }
    fn iface_requires(&mut self, f: &'p Func<'a>, args: &[Val], span: Span) -> R<()> {
        let (saved, rets) = self.iface_env(f, args, &[]);
        let r = (|| -> R<()> {
            for rq in &f.requires {
                let v = self.eval_spec(rq.expr).map_err(|(s, m)| (s, format!("interface specs may mention only the call's parameters and returns: {m}")))?;
                self.check(
                    &v.t,
                    &format!("precondition of external `{}.{}` not satisfied", f.contract, f.name),
                    span,
                    Some(rq),
                );
            }
            Ok(())
        })();
        self.env = saved;
        self.rets = rets;
        r
    }
    /// An interface function's succeeds-if conditions at this call, as one term.
    fn iface_succeeds(&mut self, f: &'p Func<'a>, args: &[Val]) -> R<String> {
        let (saved, rets) = self.iface_env(f, args, &[]);
        let r = (|| -> R<String> {
            let mut ps = vec![];
            for sp in &f.succeeds {
                ps.push(self.eval_spec(sp.expr)?.t);
            }
            Ok(if ps.len() == 1 { ps.pop().unwrap() } else { format!("(and {})", ps.join(" ")) })
        })();
        self.env = saved;
        self.rets = rets;
        r
    }
    fn iface_ensures(&mut self, f: &'p Func<'a>, args: &[Val], out: &[Val], _span: Span) -> R<()> {
        let (saved, rets) = self.iface_env(f, args, out);
        let r = (|| -> R<()> {
            for en in &f.ensures {
                let v = self.eval_spec(en.expr).map_err(|(s, m)| (s, format!("interface specs may mention only the call's parameters and returns: {m}")))?;
                self.assume(&v.t);
            }
            Ok(())
        })();
        self.env = saved;
        self.rets = rets;
        r
    }

    /// A struct's `@custom:invariant`s about the value `t`, as one term (None when it has none).
    fn struct_inv(&mut self, sn: &str, t: &str) -> R<Option<String>> {
        let prog = self.prog;
        let Some(invs) = prog.struct_invs.get(sn) else {
            return Ok(None);
        };
        let fields = prog.struct_fields(sn).cloned().unwrap_or_default();
        let saved = self.env.clone();
        for (f, ty) in &fields {
            let ft = format!("(|{sn}.{f}| {t})");
            if let Some(r) = ty.range(&ft) {
                self.read_range(&r);
            }
            self.env.insert(
                f.clone(),
                Var { ty: ty.clone(), t: ft, len: ty.fixed_len().map(|n| n.to_string()) },
            );
        }
        let mut parts = vec![];
        let mut err = None;
        for inv in invs {
            match self.eval_spec(inv.expr) {
                Ok(v) => parts.push(v.t),
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        self.env = saved;
        if let Some(e) = err {
            return Err(e);
        }
        Ok(Some(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            format!("(and {})", parts.join(" "))
        }))
    }
    /// Storage and memory start zeroed, so a struct invariant must hold of the zero value before
    /// stored values may be assumed to satisfy it.
    fn check_struct_zero(&mut self, sn: &str, span: Span) -> R<()> {
        if !self.zero_checked.insert(sn.to_string()) {
            return Ok(());
        }
        if let Some(z) = self.struct_inv(sn, &format!("|S.{sn}.zero|"))? {
            let g = std::mem::replace(&mut self.guard, "true".into());
            self.check(&z, &format!("invariant of struct `{sn}` does not hold for its zero value (storage and memory start zeroed)"), span, None);
            self.guard = g;
        }
        Ok(())
    }
    /// A struct value read from storage satisfies its invariant: every write was checked, and
    /// the zero value satisfies it.
    fn assume_stored_struct(&mut self, base: &'a Expr<'a>, v: &Val, span: Span) -> R<()> {
        if self.spec && !self.bound.is_empty() {
            return Ok(());
        }
        let Ty::Struct(sn) = &v.ty else { return Ok(()) };
        if !self.prog.struct_invs.contains_key(sn) || !self.rooted_in_state(base) {
            return Ok(());
        }
        let sn = sn.clone();
        self.check_struct_zero(&sn, span)?;
        if let Some(i) = self.struct_inv(&sn, &v.t)? {
            self.assume(&i);
        }
        Ok(())
    }
    fn rooted_in_state(&self, e: &'a Expr<'a>) -> bool {
        let c = self.c;
        crate::walk::root(e).iter().any(|r| {
            c.state.iter().any(|s| &s.name == r && !s.ghost)
                || self.aliases.get(r).is_some_and(|t| {
                    crate::walk::root(t).iter().any(|r2| c.state.iter().any(|s| &s.name == r2))
                })
        })
    }
    /// A struct value written to storage must satisfy its invariant.
    fn check_stored_struct(&mut self, target: &'a Expr<'a>, v: &Val, span: Span) -> R<()> {
        if self.spec {
            return Ok(());
        }
        let Ty::Struct(sn) = &v.ty else { return Ok(()) };
        if !self.prog.struct_invs.contains_key(sn) || !self.rooted_in_state(target) {
            return Ok(());
        }
        let sn = sn.clone();
        self.check_struct_zero(&sn, span)?;
        if let Some(i) = self.struct_inv(&sn, &v.t)? {
            self.check(
                &i,
                &format!("invariant of struct `{sn}` may not hold for the value stored"),
                span,
                None,
            );
        }
        Ok(())
    }

    /// `@custom:use L(args)`: an erased lemma call. Its requires are proved here and its ensures
    /// become facts; nothing runs and no bytecode changes.
    fn use_lemma(&mut self, sp: &Spec<'a>) -> R<()> {
        let ExprKind::Call(callee, args) = &sp.expr.peel_parens().kind else {
            return Err((sp.span, "@custom:use takes a lemma call, such as `lemma(x, y)`".into()));
        };
        let (lc, lf) = self.resolve_lemma(callee, args.exprs().count(), sp.span)?;
        if !matches!(lf.item.header.state_mutability(), ast::StateMutability::Pure) {
            return Err((sp.span, format!("lemma `{}` must be pure: a use is erased", lf.name)));
        }
        if let Some((cc, cf)) = self.cur_fn.clone() {
            let mut seen = FxHashSet::default();
            if (lc.name == cc && lf.name == cf) || self.lemma_reaches(lc, lf, &cc, &cf, &mut seen) {
                return Err((
                    sp.span,
                    format!(
                        "lemma `{}` is used by a function it reaches: a cyclic proof is not allowed",
                        lf.name
                    ),
                ));
            }
        }
        let mut vals = vec![];
        for a in args.exprs() {
            vals.push(self.eval_spec(a)?);
        }
        let saved = self.env.clone();
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, lc);
        for ((n, ty), a) in lf.params.iter().zip(&vals) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t.clone(), len: a.len.clone() });
        }
        let r = (|| -> R<()> {
            // the lemma was proved for parameter values in their types' ranges only
            for ((n, ty), a) in lf.params.iter().zip(&vals) {
                if let Some(range) = ty.range(&a.t) {
                    self.check(
                        &range,
                        &format!(
                            "argument `{n}` of lemma `{}` is out of its type's range",
                            lf.name
                        ),
                        sp.span,
                        None,
                    );
                }
            }
            for rq in &lf.requires {
                let v = self.eval_spec(rq.expr)?;
                self.check(
                    &v.t,
                    &format!("precondition of lemma `{}` not satisfied", lf.name),
                    sp.span,
                    Some(rq),
                );
            }
            for en in &lf.ensures {
                let v = self.eval_spec(en.expr)?;
                self.assume(&v.t);
            }
            Ok(())
        })();
        self.c = saved_c;
        self.env = saved;
        self.old = saved_old;
        r
    }
    /// Assumes the axioms of broadcast lemmas `lemmas`: for the whole VC with `global`, else on
    /// the current path from here on. A lemma that is not proved, or whose proof rests on the
    /// function being verified, is left out.
    fn broadcast(&mut self, lemmas: Vec<broadcast::Lemma<'p, 'a>>, global: bool) -> R<()> {
        for (lc, lf) in lemmas {
            let k = broadcast::key(lf);
            if self.broadcast_on.contains(&k) {
                continue;
            }
            if let Some(cur) = &self.cur_key
                && (*cur == k || broadcast::reaches(self.prog, (lc, lf), cur))
            {
                continue;
            }
            let ax = self.broadcast_axiom(lc, lf)?;
            if self.proved.get(&k) != Some(&true) {
                let w =
                    format!("broadcast lemma `{}` is not verified, so it is not assumed", lf.name);
                if !self.warnings.contains(&w) {
                    self.warnings.push(w);
                }
                continue;
            }
            if global {
                self.broadcast_on.insert(k);
                self.smt.send(&format!("(assert {ax})\n"));
            } else {
                self.assume(&ax);
            }
        }
        Ok(())
    }

    /// The axiom of broadcast lemma `lf`, with its specs read in `lc`: for all parameter values
    /// in range, its requires imply its ensures, instantiated at its triggers.
    fn broadcast_axiom(&mut self, lc: &'p Contract<'a>, lf: &'p Func<'a>) -> R<String> {
        let span = lf.item.header.span;
        let name = lf.name.clone();
        if !matches!(lf.item.header.state_mutability(), ast::StateMutability::Pure) {
            return Err((span, format!("broadcast lemma `{name}` must be pure")));
        }
        if lf.trusted || lf.item.body.is_none() {
            return Err((
                span,
                format!(
                    "broadcast lemma `{name}` needs a body that is verified: it cannot be trusted"
                ),
            ));
        }
        if !lf.rets.is_empty() {
            return Err((
                span,
                format!(
                    "broadcast lemma `{name}` returns values: its ensures may speak only of its parameters"
                ),
            ));
        }
        if lf.ensures.is_empty() {
            return Err((span, format!("broadcast lemma `{name}` has no ensures to broadcast")));
        }
        let saved_env = std::mem::take(&mut self.env);
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, lc);
        let nbound = self.bound.len();
        let mut decls = vec![];
        let mut syms = vec![];
        let r = (|| -> R<_> {
            let mut pre = vec![];
            for (n, ty) in &lf.params {
                let sort = ty.sort();
                if sort != "Int" && sort != "Bool" {
                    return Err((
                        span,
                        format!(
                            "parameter `{n}` of broadcast lemma `{name}` must have a value type"
                        ),
                    ));
                }
                self.n += 1;
                let sym = format!("|{n}!{}|", self.n);
                decls.push(format!("({sym} {sort})"));
                pre.extend(ty.range(&sym));
                self.env.insert(n.clone(), Var { ty: ty.clone(), t: sym.clone(), len: None });
                self.bound.push(n.clone());
                syms.push((n.clone(), sym));
            }
            for rq in &lf.requires {
                pre.push(self.eval_spec(rq.expr)?.t);
            }
            let mut post = vec![];
            for en in &lf.ensures {
                post.push(self.eval_spec(en.expr)?.t);
            }
            let mut pats = vec![];
            for group in &lf.triggers {
                let mut ts = vec![];
                for t in group {
                    ts.push((t, self.eval_spec(t.expr)?.t));
                }
                pats.push(ts);
            }
            Ok((pre, post, pats))
        })();
        self.env = saved_env;
        self.old = saved_old;
        self.c = saved_c;
        self.bound.truncate(nbound);
        let (pre, post, pats) = r?;
        let conj = |v: Vec<String>| match v.len() {
            0 => "true".to_string(),
            1 => v.into_iter().next().unwrap(),
            _ => format!("(and {})", v.join(" ")),
        };
        let post = conj(post);
        let body = if pre.is_empty() { post.clone() } else { format!("(=> {} {post})", conj(pre)) };
        if syms.is_empty() {
            return Ok(body);
        }
        let pats = broadcast::patterns(&name, &syms, &post, &pats, span)?;
        let pats: Vec<String> = pats.iter().map(|p| format!(":pattern {p}")).collect();
        Ok(format!("(forall ({}) (! {body} {}))", decls.join(" "), pats.join(" ")))
    }

    /// The contract of pure function `f` as a fact about its spec-level application `fname`:
    /// for all arguments in range where its requires and succeeds-if hold, the application
    /// satisfies its ensures. Sound because such a call returns normally (succeeds-if, which
    /// includes termination) and every value it returns satisfies the ensures; a function
    /// without a succeeds-if carries nothing, since the application of an input on which it
    /// reverts is arbitrary. Left out of the proofs the function's own proof rests on.
    fn pure_contract_axiom(
        &mut self,
        c: &'p Contract<'a>,
        f: &'p Func<'a>,
        fname: &str,
    ) -> R<Option<(Vec<String>, crate::sexp::Sexp)>> {
        if f.ensures.is_empty() || f.succeeds.is_empty() || f.rets.len() != 1 {
            return Ok(None);
        }
        let k = broadcast::key(f);
        if let Some(cur) = &self.cur_key
            && (*cur == k || broadcast::reaches(self.prog, (c, f), cur))
        {
            return Ok(None);
        }
        let home = self.prog.contract(&f.contract).unwrap_or(c);
        let saved_env = std::mem::take(&mut self.env);
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, home);
        let saved_rets = std::mem::take(&mut self.rets);
        let nbound = self.bound.len();
        let mut decls = vec![];
        let mut syms = vec![];
        let r = (|| -> R<_> {
            let mut pre = vec![];
            for (n, ty) in &f.params {
                self.n += 1;
                let sym = format!("|{n}!{}|", self.n);
                decls.push(format!("({sym} {})", ty.sort()));
                pre.extend(ty.range(&sym));
                self.env.insert(n.clone(), Var { ty: ty.clone(), t: sym.clone(), len: None });
                self.bound.push(n.clone());
                syms.push(sym);
            }
            let app = if syms.is_empty() {
                fname.to_string()
            } else {
                format!("({fname} {})", syms.join(" "))
            };
            let (rn, rty) = &f.rets[0];
            self.env.insert(rn.clone(), Var { ty: rty.clone(), t: app.clone(), len: None });
            self.rets = vec![rn.clone()];
            for rq in f.requires.iter().chain(&f.succeeds) {
                pre.push(self.eval_spec(rq.expr)?.t);
            }
            let mut post = vec![];
            for en in &f.ensures {
                post.push(self.eval_spec(en.expr)?.t);
            }
            Ok((pre, post, app))
        })();
        self.env = saved_env;
        self.old = saved_old;
        self.c = saved_c;
        self.rets = saved_rets;
        self.bound.truncate(nbound);
        let (pre, post, _app) = r?;
        let _ = decls;
        let body = format!("(=> (and true {}) (and true {}))", pre.join(" "), post.join(" "));
        Ok(ground::parse1(&body).map(|b| (syms, b)))
    }

    fn resolve_lemma(
        &self,
        callee: &'a Expr<'a>,
        n: usize,
        span: Span,
    ) -> R<(&'p Contract<'a>, &'p Func<'a>)> {
        let prog = self.prog;
        let (cname, fname) = match &callee.kind {
            ExprKind::Ident(i) => (self.c.name.clone(), i.as_str().to_string()),
            ExprKind::Member(b, m) => match &b.kind {
                ExprKind::Ident(l) => (l.as_str().to_string(), m.as_str().to_string()),
                _ => return Err((span, "unsupported lemma reference".into())),
            },
            _ => return Err((span, "unsupported lemma reference".into())),
        };
        let c = prog.contract(&cname).ok_or((span, format!("unknown contract `{cname}`")))?;
        let f = c
            .funcs
            .iter()
            .find(|f| f.name == fname && f.params.len() == n)
            .ok_or((span, format!("unknown lemma `{cname}.{fname}` with {n} arguments")))?;
        Ok((c, f))
    }
    /// Whether lemma `f` reaches function `cc.cf` through calls or uses in its body.
    fn lemma_reaches(
        &self,
        c: &'p Contract<'a>,
        f: &'p Func<'a>,
        cc: &str,
        cf: &str,
        seen: &mut FxHashSet<String>,
    ) -> bool {
        if !seen.insert(format!("{}.{}", c.name, f.name)) {
            return false;
        }
        let Some(b) = &f.item.body else { return false };
        let mut targets: Vec<(&'a Expr<'a>, usize)> = vec![];
        for st in b.stmts.iter() {
            crate::walk::all_stmts(st, &mut |s| {
                crate::walk::stmt_exprs(s, &mut |e| {
                    crate::walk::sub_exprs(e, &mut |x| {
                        if let ExprKind::Call(cal, a) = &x.kind {
                            targets.push((&**cal, a.exprs().count()));
                        }
                    })
                });
                if let Some(specs) = self.prog.stmt_specs.get(&s.span) {
                    for (tag, sp) in specs {
                        if tag == "use"
                            && let ExprKind::Call(cal, a) = &sp.expr.peel_parens().kind
                        {
                            targets.push((&**cal, a.exprs().count()));
                        }
                    }
                }
            });
        }
        for (cal, n) in targets {
            let r = match &cal.kind {
                ExprKind::Ident(i) => self.prog.contract(&c.name).and_then(|c2| {
                    c2.funcs
                        .iter()
                        .find(|g| g.name == i.as_str() && g.params.len() == n)
                        .map(|g| (c2, g))
                }),
                ExprKind::Member(b, m) => match &b.kind {
                    ExprKind::Ident(l) => self.prog.contract(l.as_str()).and_then(|c2| {
                        c2.funcs
                            .iter()
                            .find(|g| g.name == m.as_str() && g.params.len() == n)
                            .map(|g| (c2, g))
                    }),
                    _ => None,
                },
                _ => None,
            };
            if let Some((c2, g)) = r {
                if (c2.name == cc && g.name == cf) || (c2.name == c.name && g.name == f.name) {
                    return true;
                }
                if self.lemma_reaches(c2, g, cc, cf, seen) {
                    return true;
                }
            }
        }
        false
    }

    /// `@custom:reveal f(args)`: the opaque spec function's body, as a fact about this application.
    fn reveal(&mut self, sp: &Spec<'a>) -> R<()> {
        let ExprKind::Call(callee, _) = &sp.expr.peel_parens().kind else {
            return Err((sp.span, "@custom:reveal takes a call of an opaque spec function".into()));
        };
        let name = match &callee.kind {
            ExprKind::Ident(i) => i.as_str().to_string(),
            ExprKind::Member(_, m) => m.as_str().to_string(),
            _ => return Err((sp.span, "unsupported reveal".into())),
        };
        let owner = match &callee.kind {
            ExprKind::Member(b, _) => match &b.peel_parens().kind {
                ExprKind::Ident(c) => Some(c.as_str().to_string()),
                _ => None,
            },
            _ => None,
        };
        let opaque: Vec<&Func<'a>> = self
            .prog
            .contracts
            .iter()
            .filter(|c| owner.as_ref().is_none_or(|o| *o == c.name))
            .flat_map(|c| c.funcs.iter())
            .filter(|f| f.opaque && f.name == name)
            .collect();
        if !opaque.is_empty() && opaque.iter().all(|f| f.spec_body.is_none()) {
            return Err((
                sp.span,
                format!(
                    "@custom:reveal of `{name}`, whose body is not a spec body (a single `return e;` outside `unchecked`)"
                ),
            ));
        }
        for f in &opaque {
            match self.spec_recursion(f) {
                Recursion::None => {}
                Recursion::Direct if f.decreases.is_some() => {
                    // the measure's obligations, for all arguments: the function is inlined
                    // where it calls itself, so it is not verified on its own
                    let (dec, body) = (f.decreases.as_ref().unwrap(), f.spec_body.unwrap());
                    let owner = self.contract_named(&f.contract).unwrap_or(self.c);
                    let saved_c = std::mem::replace(&mut self.c, owner);
                    let saved_env = std::mem::take(&mut self.env);
                    let saved_guard = std::mem::replace(&mut self.guard, "true".into());
                    for (n, ty) in &f.params {
                        let v = self.fresh_var(n, ty);
                        self.env.insert(n.clone(), v);
                    }
                    let r = self.check_decreases(f, dec, body);
                    self.guard = saved_guard;
                    self.env = saved_env;
                    self.c = saved_c;
                    r?;
                }
                Recursion::Direct => {
                    return Err((
                        sp.span,
                        format!(
                            "@custom:reveal of recursive `{name}` needs a `@custom:decreases` measure on it, so that its definition is well founded"
                        ),
                    ));
                }
                Recursion::Mutual => {
                    return Err((
                        sp.span,
                        format!(
                            "@custom:reveal of `{name}`, which reaches itself through other spec functions: mutual recursion is not supported"
                        ),
                    ));
                }
            }
        }
        let a = self.eval_spec(sp.expr)?;
        self.reveal = Some(name);
        let b = self.eval_spec(sp.expr);
        self.reveal = None;
        let b = b?;
        // The application lies in its return type's range while the body is evaluated over the
        // integers: they are equal only where the body lies in that range.
        let eq = format!("(= {} {})", a.t, b.t);
        let unbounded = !opaque.is_empty() && opaque.iter().all(|f| f.unbounded);
        match a.ty.range(&b.t).filter(|_| !unbounded) {
            Some(r) => self.assume(&format!("(=> {r} {eq})")),
            None => self.assume(&eq),
        }
        Ok(())
    }

    /// Whether spec function `f`'s body applies `f`: directly, or only through other spec
    /// functions' bodies.
    fn spec_recursion(&self, f: &Func<'a>) -> Recursion {
        let Some(body) = f.spec_body else { return Recursion::None };
        let called = |e: &'a Expr<'a>| -> Vec<(String, usize)> {
            let mut out = vec![];
            walk::sub_exprs(e, &mut |x| {
                if let ExprKind::Call(c, args) = &x.kind {
                    match &c.peel_parens().kind {
                        ExprKind::Ident(i) => out.push((i.as_str().to_string(), args.len())),
                        ExprKind::Member(_, m) => out.push((m.as_str().to_string(), args.len())),
                        _ => {}
                    }
                }
            });
            out
        };
        let me = (f.name.clone(), f.params.len());
        let direct = called(body);
        if direct.contains(&me) {
            return Recursion::Direct;
        }
        let mut seen: FxHashSet<(String, usize)> = FxHashSet::default();
        let mut work = direct;
        while let Some(k) = work.pop() {
            if !seen.insert(k.clone()) {
                continue;
            }
            for g in self.prog.contracts.iter().flat_map(|c| c.funcs.iter()) {
                if g.name == k.0
                    && g.params.len() == k.1
                    && let Some(b) = g.spec_body
                {
                    let next = called(b);
                    if next.contains(&me) {
                        return Recursion::Mutual;
                    }
                    work.extend(next);
                }
            }
        }
        Recursion::None
    }

    /// The well-foundedness of a recursive opaque spec function: at each application of itself
    /// in its body, under the conditions that guard it there, its measure is `>= 0` and the
    /// measure of the application's arguments is smaller.
    fn check_decreases(&mut self, f: &'p Func<'a>, dec: &'p Spec<'a>, body: &'a Expr<'a>) -> R<()> {
        type Site<'a> = (Vec<(&'a Expr<'a>, bool)>, Vec<&'a Expr<'a>>);
        fn collect<'a>(
            f: &Func<'a>,
            e: &'a Expr<'a>,
            conds: &[(&'a Expr<'a>, bool)],
            out: &mut Vec<Site<'a>>,
        ) {
            match &e.peel_parens().kind {
                ExprKind::Ternary(c, a, b) => {
                    collect(f, c, conds, out);
                    let mut t = conds.to_vec();
                    t.push((c, true));
                    collect(f, a, &t, out);
                    let mut el = conds.to_vec();
                    el.push((c, false));
                    collect(f, b, &el, out);
                }
                ExprKind::Binary(l, op, r) if matches!(op.kind, BinOpKind::And | BinOpKind::Or) => {
                    collect(f, l, conds, out);
                    let mut c2 = conds.to_vec();
                    c2.push((l, op.kind == BinOpKind::And));
                    collect(f, r, &c2, out);
                }
                ExprKind::Call(callee, args) => {
                    let name = match &callee.peel_parens().kind {
                        ExprKind::Ident(i) => Some(i.as_str()),
                        ExprKind::Member(_, m) => Some(m.as_str()),
                        _ => None,
                    };
                    if name == Some(f.name.as_str()) && args.len() == f.params.len() {
                        out.push((conds.to_vec(), args.exprs().collect()));
                    }
                    for a in args.exprs() {
                        collect(f, a, conds, out);
                    }
                }
                _ => walk::sub_exprs_direct(e, &mut |x| collect(f, x, conds, out)),
            }
        }
        let mut sites = vec![];
        collect(f, body, &[], &mut sites);
        let d0 = self.eval_spec(dec.expr)?.t;
        for (conds, args) in sites {
            let mut cs = vec!["true".to_string()];
            for (c, pol) in conds {
                let v = self.eval_spec(c)?.t;
                cs.push(if pol { v } else { format!("(not {v})") });
            }
            let mut vals = vec![];
            for a in &args {
                vals.push(self.eval_spec(a)?);
            }
            let mut saved = vec![];
            for ((n, ty), v) in f.params.iter().zip(vals) {
                saved.push((n.clone(), self.env.insert(n.clone(), Var { ty: ty.clone(), ..v })));
            }
            let d1 = self.eval_spec(dec.expr);
            for (n, old) in saved {
                match old {
                    Some(v) => self.env.insert(n, v),
                    None => self.env.remove(&n),
                };
            }
            let d1 = d1?.t;
            self.check(
                &format!("(=> (and {}) (and (<= 0 {d0}) (< {d1} {d0})))", cs.join(" ")),
                &format!("the decreases measure of recursive `{}` must stay >= 0 and decrease at each recursive application", f.name),
                dec.span,
                Some(dec),
            );
        }
        Ok(())
    }

    /// Evaluate a spec subexpression that matters only where `cond` holds.
    fn under_spec_cond<T>(&mut self, cond: String, f: impl FnOnce(&mut Self) -> T) -> T {
        self.spec_cond.push(cond);
        let r = f(self);
        self.spec_cond.pop();
        r
    }

    /// Prove, then keep as a fact (Verus `assert`).
    fn prove(&mut self, phi: &str, kind: &str, span: Span, spec: Option<&Spec<'a>>) {
        self.check(phi, kind, span, spec);
        self.assume(phi);
    }
    /// A Solidity panic condition: reverts at runtime (assume), or an error in --strict mode.
    /// Record that the current path reverts when `cond` holds.
    pub(crate) fn reverts_if(&mut self, cond: &str) {
        if self.spec || self.guard == "false" || cond == "false" {
            return;
        }
        self.revert_sites.push(if cond == "true" {
            self.guard.clone()
        } else {
            format!("(and {} {cond})", self.guard)
        });
    }

    fn panic_unless(&mut self, phi: &str, what: &str, span: Span) {
        if self.spec {
            return;
        }
        self.reverts_if(&format!("(not {phi})"));
        if self.strict { self.prove(phi, what, span, None) } else { self.assume(phi) }
    }

    fn merge(&mut self, states: Vec<(String, Env)>) -> (String, Env) {
        let live: Vec<(String, Env)> = states.into_iter().filter(|(g, _)| g != "false").collect();
        if live.is_empty() {
            return ("false".into(), self.env.clone());
        }
        if live.len() == 1 {
            return live.into_iter().next().unwrap();
        }
        let gs: Vec<String> = live.iter().map(|(g, _)| g.clone()).collect();
        let guard = self.def("g", "Bool", &format!("(or {})", gs.join(" ")));
        let mut env = Env::new();
        let keys: Vec<String> = live[0]
            .1
            .keys()
            .filter(|k| live.iter().all(|(_, e)| e.contains_key(*k)))
            .cloned()
            .collect();
        for k in keys {
            let first = live[0].1[&k].clone();
            // A local declared with different types in sibling scopes (and captured by early
            // returns) cannot be live after the merge and would produce an ill-sorted `ite`.
            if !live.iter().all(|(_, e)| e[&k].ty.sort() == first.ty.sort()) {
                continue;
            }
            let pick = |f: &dyn Fn(&Var) -> Option<String>| -> Option<String> {
                let ts: Vec<Option<String>> = live.iter().map(|(_, e)| f(&e[&k])).collect();
                if ts.iter().all(|t| *t == ts[0]) {
                    return ts[0].clone();
                }
                let mut acc = ts.last().unwrap().clone().unwrap_or("0".into());
                for i in (0..ts.len() - 1).rev() {
                    acc = format!("(ite {} {} {acc})", gs[i], ts[i].clone().unwrap_or("0".into()));
                }
                Some(acc)
            };
            let t = pick(&|v| Some(v.t.clone())).unwrap();
            let len = pick(&|v| v.len.clone());
            let sort = first.ty.sort();
            // a binding every state agrees on keeps its term (memory bytes in assembly are
            // recognised by their canonical terms)
            let t = if t == first.t { t } else { self.def(&k, &sort, &t) };
            let len = len.map(|l| self.def(&format!("{k}.length"), "Int", &l));
            env.insert(k, Var { ty: first.ty, t, len });
        }
        (guard, env)
    }

    // ---------------------------------------------------------------- function driver
    pub(crate) fn verify_fn(&mut self, f: &'p Func<'a>) -> FnReport {
        self.horn_hints.clear();
        let at = self.begin_fn(f);
        let mut r = self.verify_fn_inner(f);
        // Spacer's proposals become candidates of one more run, checked like every other.
        if self.infer
            && r.is_ok()
            && !self.fails.is_empty()
            && !self.loop_recs.is_empty()
            && self.smt.timeout_ms() > 0
        {
            let hints = self.horn_fallback(self.smt.transcript_from(at));
            if !hints.is_empty() {
                self.smt.send("(pop 1)\n");
                self.horn_hints = hints;
                self.begin_fn(f);
                r = self.verify_fn_inner(f);
                self.horn_hints.clear();
            }
        }
        self.smt.send("(pop 1)\n");
        FnReport {
            name: format!("{}.{}", self.c.name, f.name),
            checks: self.checks,
            fails: std::mem::take(&mut self.fails),
            unsupported: r.err(),
            warnings: std::mem::take(&mut self.warnings),
            inferred: std::mem::take(&mut self.inferred),
        }
    }

    /// Open the solver scope of `f` and reset the per-function state; returns where the
    /// scope's transcript starts.
    fn begin_fn(&mut self, f: &'p Func<'a>) -> usize {
        self.smt.send(&format!("(push 1)\n; ===== {}.{}\n", self.c.name, f.name));
        let at = self.smt.transcript_len();
        self.clear_scope();
        self.smt.clear_error();
        self.fails.clear();
        self.warnings.clear();
        self.zero_checked.clear();
        self.cur_fn = Some((f.contract.clone(), f.name.clone()));
        self.houdini_memo.clear();
        self.all_defs.clear();
        self.qfacts.clear();
        self.pure_axioms.clear();
        // the switch of the quantified facts: on in every query but grounded ones (only where
        // specs quantify, so other programs' queries read as before)
        self.smt.qon = !self.smt.recording() && !self.prog.quants.is_empty();
        if self.smt.qon {
            self.smt.send("(declare-const |qon| Bool)\n");
        }
        self.fn_transcript_at = self.smt.transcript_len();
        self.cur_key = Some(broadcast::key(f));
        self.broadcast_on.clear();
        self.checks = 0;
        self.cur_func = Some(f);
        self.inferred.clear();
        self.loop_recs.clear();
        self.failed_goals.clear();
        at
    }

    fn init_env(&mut self, ctor: bool) -> R<()> {
        self.inv_entry.clear();
        self.revert_sites.clear();
        self.env.clear();
        self.guard = "true".into();
        self.old = None;
        self.frames.clear();
        self.loops.clear();
        self.ph.clear();
        self.cex_terms.clear();
        self.splits.clear();
        self.aliases.clear();
        self.slocals.clear();
        self.alias_env.clear();
        self.alias_owner.clear();
        self.ret_alias = None;
        self.cur.clear();
        let this = self.decl("this", &Ty::Addr);
        // no contract runs at the zero address: nothing can be deployed there
        self.smt.send(&format!(
            "(assert (not (= {this} 0)))
"
        ));
        self.env.insert(
            "this".into(),
            Var { ty: Ty::Contract(self.c.name.clone()), t: this, len: None },
        );
        for (n, ty) in [
            ("msg.sender", Ty::Addr),
            ("msg.value", Ty::Uint(256)),
            ("block.timestamp", Ty::Uint(256)),
            ("block.number", Ty::Uint(256)),
            ("block.chainid", Ty::Uint(256)),
            ("tx.origin", Ty::Addr),
            ("tx.gasprice", Ty::Uint(256)),
            ("msg.sig", Ty::Bytes(32)),
            ("msg.data", Ty::Opaque),
            ("block.basefee", Ty::Uint(256)),
            ("block.blobbasefee", Ty::Uint(256)),
            ("block.coinbase", Ty::Addr),
            ("block.prevrandao", Ty::Uint(256)),
            ("block.difficulty", Ty::Uint(256)),
            ("block.gaslimit", Ty::Uint(256)),
        ] {
            let v = self.fresh_var(n, &ty);
            if n == "msg.sender" {
                self.cex_terms.push((n.into(), v.t.clone()));
                // nobody holds the zero address's key, so no call comes from it
                self.smt.send(&format!(
                    "(assert (not (= {} 0)))
",
                    v.t
                ));
            }
            self.env.insert(n.into(), v);
        }
        let c = self.c;
        for sv in c.state.iter().filter(|s| !s.constant) {
            // transient storage is not known to be clear when a constructor runs (another
            // create in the same transaction may have used the address): keep it arbitrary
            let v = if ctor
                && !sv.immutable
                && sv.name != "__balance"
                && sv.name != "__code_epoch"
                && !sv.transient
            {
                self.zero_var(&sv.ty)
            } else {
                self.fresh_var(&sv.name, &sv.ty)
            };
            if (!ctor && sv.ty.bounds().is_some() || matches!(sv.ty, Ty::Bool)) && !sv.ghost {
                self.cex_terms.push((sv.name.clone(), v.t.clone()));
            }
            self.env.insert(sv.name.clone(), v);
        }
        Ok(())
    }

    fn verify_fn_inner(&mut self, f: &'p Func<'a>) -> R<()> {
        if let Some((sp, t)) = f.orphans.first() {
            return Err((
                *sp,
                format!(
                    "spec comment `{t}` is attached to no statement: only @custom:assert, @custom:assume and @custom:ghost may end a block; put a statement after it"
                ),
            ));
        }
        if f.broadcast {
            // Its axiom must be well formed (a pure lemma with a valid trigger) to be proved.
            self.broadcast_axiom(self.c, f)?;
        }
        let lemmas = broadcast::active(self.prog, self.c, f)?;
        self.broadcast(lemmas, true)?;
        let ctor = f.item.kind.is_constructor();
        self.init_env(ctor)?;
        self.rets = f.rets.iter().map(|(n, _)| n.clone()).collect();
        for (n, ty) in &f.params {
            let v = self.fresh_var(n, ty);
            if ty.bounds().is_some() || matches!(ty, Ty::Bool) {
                self.cex_terms.push((n.clone(), v.t.clone()));
            }
            self.env.insert(n.clone(), v);
        }
        for (n, ty) in &f.rets {
            let z = self.zero_var(ty);
            self.env.insert(n.clone(), z);
        }
        for (p, (n, ty)) in f.item.header.returns().iter().zip(&f.rets) {
            if p.data_location == Some(ast::DataLocation::Storage) {
                self.slocals.insert(n.clone(), ty.clone());
            }
        }
        let c = self.c;
        if ctor {
            for sv in c.state.iter().filter(|s| !s.constant) {
                if let Some(init) = sv.init {
                    let v = self.eval(init)?;
                    self.env.insert(sv.name.clone(), Var { ty: sv.ty.clone(), t: v.t, len: v.len });
                }
            }
            // Solidity order: every base constructor's arguments are evaluated first, from the
            // most derived constructor down (a base constructor's modifier list can pass arguments
            // to its own bases, evaluated with its parameters bound), then bodies run base-first.
            let mut argvals: FxHashMap<String, Vec<Val>> = FxHashMap::default();
            {
                let mut sources: ModifierSources<'a> = vec![(&f.item.header.modifiers[..], vec![])];
                for (bn, a) in &c.base_args {
                    if !argvals.contains_key(bn) {
                        let vals = a.exprs().map(|x| self.eval(x)).collect::<R<Vec<_>>>()?;
                        argvals.insert(bn.clone(), vals);
                    }
                }
                for (bn, bf) in c.base_ctors.iter().rev() {
                    let mut found = argvals.contains_key(bn);
                    if !found {
                        for (mods, scope) in sources.iter() {
                            if let Some(m) = mods.iter().find(|m| m.name.last().as_str() == bn) {
                                let mut saved = vec![];
                                for (n, ty, v) in scope {
                                    saved.push((n.clone(), self.env.remove(n)));
                                    self.bind(n, ty.clone(), v.clone());
                                }
                                let vals = m
                                    .arguments
                                    .exprs()
                                    .map(|x| self.eval(x))
                                    .collect::<R<Vec<_>>>();
                                for (n, old) in saved {
                                    match old {
                                        Some(v) => self.env.insert(n, v),
                                        None => self.env.remove(&n),
                                    };
                                }
                                argvals.insert(bn.clone(), vals?);
                                found = true;
                                break;
                            }
                        }
                    }
                    if !found && bf.header.parameters.is_empty() {
                        argvals.insert(bn.clone(), vec![]);
                    }
                    if let Some(vals) = argvals.get(bn) {
                        let scope = bf
                            .header
                            .parameters
                            .iter()
                            .zip(vals.iter())
                            .map(|(p, v)| {
                                (
                                    p.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                                    self.ty_of_decl(&p.ty),
                                    v.clone(),
                                )
                            })
                            .collect();
                        sources.push((&bf.header.modifiers[..], scope));
                    }
                }
            }
            for (bn, bf) in &c.base_ctors {
                let vals = match argvals.get(bn) {
                    Some(v) if v.len() == bf.header.parameters.len() => v.clone(),
                    // an abstract contract may leave base arguments to its subclasses: any value
                    None if c.kind == ast::ContractKind::AbstractContract => {
                        let ps: Vec<(String, Ty)> = bf
                            .header
                            .parameters
                            .iter()
                            .map(|p| {
                                (
                                    p.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                                    self.ty_of_decl(&p.ty),
                                )
                            })
                            .collect();
                        ps.iter().map(|(n, t)| self.fresh_var(n, t)).collect()
                    }
                    _ => {
                        return Err((
                            bf.header.span,
                            format!("arguments for base constructor {bn} not found"),
                        ));
                    }
                };
                let mut bound = vec![];
                for (p, v) in bf.header.parameters.iter().zip(vals) {
                    let n = p.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                    let ty = self.ty_of_decl(&p.ty);
                    bound.push((n.clone(), self.env.remove(&n)));
                    self.bind(&n, ty, v);
                }
                if let Some(b) = &bf.body {
                    self.frames.push(Frame { rets: vec![], exits: vec![] });
                    let saved_scopes = std::mem::take(&mut self.local_scopes);
                    let r = self.in_scope(|vc| vc.exec_block(b));
                    self.local_scopes = saved_scopes;
                    r?;
                    let fr = self.frames.pop().unwrap();
                    let mut st = fr.exits;
                    st.push((self.guard.clone(), self.env.clone()));
                    let (g, e) = self.merge(st);
                    self.guard = g;
                    self.env = e;
                }
                for (n, old) in bound {
                    match old {
                        Some(v) => self.env.insert(n, v),
                        None => self.env.remove(&n),
                    };
                }
            }
        } else if f.is_entry() || !f.has_contract() {
            // An internal function without its own contract is inlined at every call site, which
            // is where it is really checked; its standalone run starts from a state satisfying the
            // invariants, so it does not report invariant failures no caller can produce.
            for inv in &c.invariants {
                let v = self.eval_spec(inv.expr)?;
                self.assume(&v.t);
                self.inv_entry.insert(v.t);
            }
        }
        for r in &f.requires {
            let v = self.eval_spec(r.expr)?;
            self.assume(&v.t);
        }
        // Entry effects of the transaction, after the invariants and requires were assumed of the
        // state it starts from: block time moves forward, and the EVM credits msg.value before
        // running the callee. A non-payable entry point reverts on value, as its callvalue check
        // does, so a succeeds-if must rule value out.
        if (f.is_entry() || ctor)
            && let (Some(t), Some(now)) =
                (self.env.get("__time").cloned(), self.env.get("block.timestamp").cloned())
        {
            if !ctor {
                self.assume(&format!("(>= {} {})", now.t, t.t));
            }
            self.bind("__time", t.ty.clone(), Self::val(t.ty, now.t));
        }
        if f.is_entry()
            && let (Some(bal), Some(this), Some(val)) = (
                self.env.get("__balance").cloned(),
                self.env.get("this").cloned(),
                self.env.get("msg.value").cloned(),
            )
        {
            if f.item.header.state_mutability() == ast::StateMutability::Payable {
                let pre = format!("(select {} {})", bal.t, this.t);
                self.read_range(&Ty::Uint(256).range(&pre).unwrap());
                let nb = format!("(store {b} {t} (+ {pre} {v}))", b = bal.t, t = this.t, v = val.t);
                self.bind("__balance", bal.ty.clone(), Self::val(bal.ty, nb));
            } else {
                let zero = format!("(= {} 0)", val.t);
                self.reverts_if(&format!("(not {zero})"));
                self.assume(&zero);
                self.non_payable_entry = true;
            }
        }
        self.old = Some(self.env.clone());
        // liveness: the pre-state condition of each succeeds_if, and the entry guard
        let mut live_pre = vec![];
        for sp in &f.succeeds {
            let v = self.eval_spec(sp.expr)?;
            live_pre.push((sp, v.t));
        }
        let entry_guard = self.guard.clone();
        if f.trusted || (f.item.body.is_none() && !f.synthetic) {
            return Ok(());
        }
        if f.opaque
            && let (Some(dec), Some(body)) = (&f.decreases, f.spec_body)
        {
            self.check_decreases(f, dec, body)?;
        }
        self.frames.push(Frame { rets: f.rets.clone(), exits: vec![] });
        self.exec_fn_body(f, 0)?;
        let fr = self.frames.pop().unwrap();
        let mut states = fr.exits;
        states.push((self.guard.clone(), self.env.clone()));
        let (g, e) = self.merge(states);
        self.guard = g;
        self.env = e;
        for (n, _) in &f.rets {
            self.check_raw_enum(n, f.item.header.span)?;
        }
        if self.guard == "false" || {
            // satisfiable as a rule, which a solver may not show under quantified assumptions:
            // a bounded query of z3 alone, whose unknown means no warning
            self.smt.role = Some(Role::Advisory);
            let ms = self.smt.timeout_ms().min(2_000);
            matches!(self.smt.check_quick(&self.guard.clone(), "false", ms), Res::Unsat)
        } {
            self.warnings.push("no execution of this function can return normally (contradictory requires/invariants, or it always reverts); its postconditions hold vacuously".into());
        }
        // succeeds_if P: every pre-state satisfying the entry facts and P reaches a normal return,
        // i.e. (entry guard and P) implies the merged guard of the normal exits.
        let _ = &entry_guard;
        let sites = if self.revert_sites.is_empty() {
            "false".to_string()
        } else {
            format!("(or {})", self.revert_sites.join(" "))
        };
        for (sp, p) in live_pre {
            let exit = std::mem::replace(&mut self.guard, p);
            self.check(
                &format!("(not {sites})"),
                "function may revert where @custom:succeeds_if says it returns",
                sp.span,
                Some(sp),
            );
            self.guard = exit;
        }
        // A lemma's ensures are assumed at each `@custom:use`, which a lemma that reverts would
        // make vacuous: what lemmas run must return normally wherever their requires hold.
        if f.ghost_fn {
            let exit = std::mem::replace(&mut self.guard, "true".into());
            self.check(
                &format!("(not {sites})"),
                "ghost function may revert: what `@custom:use` runs must return wherever its requires hold",
                f.item.header.span,
                None,
            );
            self.guard = exit;
        }
        for en in &f.ensures {
            let saved_guard = self.guard.clone();
            let v = self.eval_spec(en.expr)?;
            self.check(&v.t, "postcondition not satisfied", en.span, Some(en));
            self.guard = saved_guard;
        }
        if !f.modifies.is_empty() {
            self.check_modifies(f)?;
        }
        if f.is_entry() {
            let kind = if ctor {
                "contract invariant not established by constructor"
            } else {
                "contract invariant not preserved"
            };
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(items, kind, f.item.header.span);
            if !ctor && !c.call_stable.is_empty() {
                for rel in &c.call_stable {
                    let saved_guard = self.guard.clone();
                    let v = self.eval_spec(rel.expr)?;
                    self.check(
                        &v.t,
                        "call-stable relation not kept from entry to exit",
                        f.item.header.span,
                        Some(rel),
                    );
                    self.guard = saved_guard;
                }
                self.check_call_stable_preorder(f.item.header.span)?;
            }
            // Transient storage is cleared when the transaction ends, and the next one starts
            // from that state: invariants over it must also hold with it cleared.
            let trans: Vec<(String, Ty)> = c
                .state
                .iter()
                .filter(|s| s.transient)
                .map(|s| (s.name.clone(), s.ty.clone()))
                .collect();
            for inv in &c.invariants {
                if !trans.iter().any(|(n, _)| inv.text.contains(n.as_str())) {
                    continue;
                }
                let saved = self.env.clone();
                for (n, ty) in &trans {
                    let z = self.zero_var(ty);
                    self.env.insert(n.clone(), z);
                }
                let v = self.eval_spec(inv.expr);
                self.env = saved;
                let v = v?;
                self.check(
                    &v.t,
                    "contract invariant must also hold once transient storage is cleared at the end of the transaction",
                    f.item.header.span,
                    Some(inv),
                );
            }
        }
        Ok(())
    }

    /// Resolves a `@custom:modifies` storage path expression in `pre_env`.
    fn resolve_modifies_path(
        &mut self,
        e: &'a Expr<'a>,
        f: &'p Func<'a>,
        pre_env: &Env,
        span: Span,
    ) -> R<ModPath> {
        enum AstSeg<'a> {
            Field(String),
            Index(&'a Expr<'a>),
        }
        fn unwind<'a>(e: &'a Expr<'a>, out: &mut Vec<AstSeg<'a>>) -> &'a Expr<'a> {
            match &e.peel_parens().kind {
                ExprKind::Member(b, m) => {
                    out.push(AstSeg::Field(m.as_str().to_string()));
                    unwind(b, out)
                }
                ExprKind::Index(b, IndexKind::Index(Some(idx))) => {
                    out.push(AstSeg::Index(idx));
                    unwind(b, out)
                }
                _ => e.peel_parens(),
            }
        }
        let mut rev_segs = vec![];
        let base = unwind(e, &mut rev_segs);
        rev_segs.reverse();

        // Evaluate an expression in `env` under spec mode.
        let eval_in = |vc: &mut Self, expr: &'a Expr<'a>, env: &Env| -> R<Val> {
            let saved_env = std::mem::replace(&mut vc.env, env.clone());
            let saved_old = vc.old.replace(env.clone());
            let r = vc.eval_spec(expr);
            vc.env = saved_env;
            vc.old = saved_old;
            r
        };

        // Resolve the base of the path into an `(env_key, evaluated_prefix_segs)` pair.
        let mut root_key: Option<String> = None;
        let mut prefix_segs: Vec<ModSeg> = vec![];
        let mut cur_base = base;
        let mut cur_env = pre_env.clone();
        let mut cur_owner = self.c;
        let mut depth = 0;
        while root_key.is_none() {
            if depth > 8 {
                return Err((span, "@custom:modifies path resolution exceeded depth limit".into()));
            }
            depth += 1;
            match &cur_base.kind {
                ExprKind::Ident(id) => {
                    let n = id.as_str();
                    let is_state = self
                        .c
                        .state
                        .iter()
                        .chain(self.host.state.iter())
                        .any(|s| s.name == n && !s.constant && !s.immutable);
                    let is_sparam =
                        f.item.header.parameters.iter().zip(&f.params).any(|(p, (pn, _))| {
                            p.data_location == Some(ast::DataLocation::Storage) && pn == n
                        });
                    if !is_state && !is_sparam {
                        return Err((
                            span,
                            format!(
                                "`{n}` in @custom:modifies is not a mutable storage variable or storage parameter"
                            ),
                        ));
                    }
                    if pre_env.contains_key(n) {
                        root_key = Some(n.to_string());
                    } else if pre_env.contains_key(&format!("@host.{n}")) {
                        root_key = Some(format!("@host.{n}"));
                    } else {
                        return Err((span, format!("`{n}` in @custom:modifies is not in scope")));
                    }
                }
                ExprKind::Call(callee, args) => {
                    let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                    let mut resolved = false;
                    match &callee.peel_parens().kind {
                        ExprKind::Ident(id) => {
                            let n = id.as_str();
                            let lookup = if cur_owner.kind == ast::ContractKind::Library {
                                cur_owner
                            } else {
                                self.host
                            };
                            if let Some(g) = lookup
                                .funcs
                                .iter()
                                .find(|g| g.name == n && g.params.len() == argv.len())
                                && let Some(sb) = g.spec_body
                            {
                                let mut next_env = cur_env.clone();
                                for ((pn, pty), a) in g.params.iter().zip(&argv) {
                                    let v = eval_in(self, a, &cur_env)?;
                                    next_env.insert(
                                        pn.clone(),
                                        Var { ty: pty.clone(), t: v.t, len: v.len },
                                    );
                                }
                                let mut sub = vec![];
                                let next_base = unwind(sb, &mut sub);
                                sub.reverse();
                                let mut eval_sub = vec![];
                                for seg in sub {
                                    match seg {
                                        AstSeg::Field(fnm) => eval_sub.push(ModSeg::Field(fnm)),
                                        AstSeg::Index(ix) => {
                                            let iv = eval_in(self, ix, &next_env)?;
                                            eval_sub.push(ModSeg::Index(iv.t));
                                        }
                                    }
                                }
                                eval_sub.extend(prefix_segs);
                                prefix_segs = eval_sub;
                                cur_base = next_base;
                                cur_env = next_env;
                                cur_owner = lookup;
                                resolved = true;
                            }
                        }
                        ExprKind::Member(mb, m) => {
                            if let ExprKind::Ident(lib_id) = &mb.peel_parens().kind
                                && let Some(lib) = self
                                    .prog
                                    .contract(lib_id.as_str())
                                    .filter(|c| c.kind == ast::ContractKind::Library)
                                && let Some(g) = lib
                                    .funcs
                                    .iter()
                                    .find(|g| g.name == m.as_str() && g.params.len() == argv.len())
                            {
                                if let Some(sb) = g.spec_body {
                                    let mut next_env = cur_env.clone();
                                    for ((pn, pty), a) in g.params.iter().zip(&argv) {
                                        let v = eval_in(self, a, &cur_env)?;
                                        next_env.insert(
                                            pn.clone(),
                                            Var { ty: pty.clone(), t: v.t, len: v.len },
                                        );
                                    }
                                    let mut sub = vec![];
                                    let next_base = unwind(sb, &mut sub);
                                    sub.reverse();
                                    let mut eval_sub = vec![];
                                    for seg in sub {
                                        match seg {
                                            AstSeg::Field(fnm) => eval_sub.push(ModSeg::Field(fnm)),
                                            AstSeg::Index(ix) => {
                                                let iv = eval_in(self, ix, &next_env)?;
                                                eval_sub.push(ModSeg::Index(iv.t));
                                            }
                                        }
                                    }
                                    eval_sub.extend(prefix_segs);
                                    prefix_segs = eval_sub;
                                    cur_base = next_base;
                                    cur_env = next_env;
                                    cur_owner = lib;
                                    resolved = true;
                                } else if let Some((pidx, _)) =
                                    crate::prog::extract_lib_slot_accessor(g)
                                    && let Some(arg) = argv.get(pidx)
                                    && let Some(val) = crate::prog::eval_const_slot(
                                        arg,
                                        cur_owner,
                                        &self.prog.contracts,
                                        0,
                                    )
                                    && let Some((sv_name, _, _)) = self.host.slot_vars.get(&val)
                                {
                                    let key = if pre_env.contains_key(sv_name) {
                                        sv_name.clone()
                                    } else {
                                        format!("@host.{sv_name}")
                                    };
                                    root_key = Some(key);
                                    resolved = true;
                                }
                            }
                        }
                        _ => {}
                    }
                    if !resolved {
                        return Err((
                            span,
                            "unsupported call in @custom:modifies path (must be a storage variable, storage parameter, or ERC-7201 storage getter)".into(),
                        ));
                    }
                }
                _ => {
                    return Err((
                        span,
                        "@custom:modifies target must be a mutable storage path".into(),
                    ));
                }
            }
        }
        let env_key = root_key.unwrap();
        let mut segs = prefix_segs;
        for seg in rev_segs {
            match seg {
                AstSeg::Field(fnm) => segs.push(ModSeg::Field(fnm)),
                AstSeg::Index(ix) => {
                    let iv = eval_in(self, ix, pre_env)?;
                    segs.push(ModSeg::Index(iv.t));
                }
            }
        }
        let Some(root_var) = pre_env.get(&env_key) else {
            return Err((span, format!("storage root `{env_key}` not found in pre-state")));
        };
        let mut ty = root_var.ty.clone();
        for seg in &segs {
            match seg {
                ModSeg::Field(fnm) => {
                    let Ty::Struct(sn) = &ty else {
                        return Err((
                            span,
                            format!("field `.{fnm}` in @custom:modifies on non-struct type"),
                        ));
                    };
                    let Some(fty) = self
                        .prog
                        .struct_fields(sn)
                        .and_then(|fs| fs.iter().find(|(n, _)| n == fnm).map(|(_, t)| t.clone()))
                    else {
                        return Err((
                            span,
                            format!("struct `{sn}` has no field `{fnm}` in @custom:modifies"),
                        ));
                    };
                    ty = fty;
                }
                ModSeg::Index(_) => match &ty {
                    Ty::Map(_, v) | Ty::Arr(v, _) => ty = (**v).clone(),
                    _ => {
                        return Err((
                            span,
                            "index in @custom:modifies on non-mapping/array type".into(),
                        ));
                    }
                },
            }
        }
        Ok(ModPath { env_key, segs, leaf_ty: ty, span })
    }

    fn read_mod_path(&self, root: &Var, segs: &[ModSeg]) -> Var {
        let mut cur = root.clone();
        for seg in segs {
            match seg {
                ModSeg::Field(fnm) => {
                    let Ty::Struct(sn) = &cur.ty else { unreachable!() };
                    let fty = self
                        .prog
                        .struct_fields(sn)
                        .unwrap()
                        .iter()
                        .find(|(n, _)| n == fnm)
                        .unwrap()
                        .1
                        .clone();
                    let len = if matches!(fty, Ty::Arr(_, None)) {
                        Some(format!("(|{sn}.{fnm}.length| {})", cur.t))
                    } else {
                        None
                    };
                    cur = Var { ty: fty, t: format!("(|{sn}.{fnm}| {})", cur.t), len };
                }
                ModSeg::Index(k) => {
                    let vty = match &cur.ty {
                        Ty::Map(_, v) | Ty::Arr(v, _) => (**v).clone(),
                        _ => unreachable!(),
                    };
                    cur = Var { ty: vty, t: format!("(select {} {k})", cur.t), len: None };
                }
            }
        }
        cur
    }

    fn write_mod_path(&mut self, cur: &Var, segs: &[ModSeg], new_val: &Var) -> Var {
        let Some((first, rest)) = segs.split_first() else {
            return new_val.clone();
        };
        match first {
            ModSeg::Index(k) => {
                let vty = match &cur.ty {
                    Ty::Map(_, v) | Ty::Arr(v, _) => (**v).clone(),
                    _ => unreachable!(),
                };
                let sub_cur = Var { ty: vty, t: format!("(select {} {k})", cur.t), len: None };
                let sub_new = self.write_mod_path(&sub_cur, rest, new_val);
                Var {
                    ty: cur.ty.clone(),
                    t: format!("(store {} {k} {})", cur.t, sub_new.t),
                    len: cur.len.clone(),
                }
            }
            ModSeg::Field(fnm) => {
                let Ty::Struct(sn) = &cur.ty else { unreachable!() };
                let sfields = self.prog.struct_fields(sn).unwrap().clone();
                let fty = sfields.iter().find(|(n, _)| n == fnm).unwrap().1.clone();
                let sub_len = if matches!(fty, Ty::Arr(_, None)) {
                    Some(format!("(|{sn}.{fnm}.length| {})", cur.t))
                } else {
                    None
                };
                let sub_cur = Var { ty: fty, t: format!("(|{sn}.{fnm}| {})", cur.t), len: sub_len };
                let sub_new = self.write_mod_path(&sub_cur, rest, new_val);
                let mut args: Vec<String> = sfields
                    .iter()
                    .map(|(f, _)| {
                        if f == fnm { sub_new.t.clone() } else { format!("(|{sn}.{f}| {})", cur.t) }
                    })
                    .collect();
                for f in dyn_fields(&sfields) {
                    let len = if f == *fnm {
                        sub_new.len.clone().unwrap_or_else(|| self.decl("len", &Ty::Uint(256)))
                    } else {
                        format!("(|{sn}.{f}.length| {})", cur.t)
                    };
                    args.push(len);
                }
                Var { ty: cur.ty.clone(), t: format!("(|mk.{sn}| {})", args.join(" ")), len: None }
            }
        }
    }

    /// Proves that `f`'s body only writes locations listed in its `@custom:modifies` clauses.
    fn check_modifies(&mut self, f: &'p Func<'a>) -> R<()> {
        let Some(pre_env) = self.old.clone() else { return Ok(()) };
        let mut paths = vec![];
        for sp in &f.modifies {
            paths.push(self.resolve_modifies_path(sp.expr, f, &pre_env, sp.span)?);
        }
        let default_span = f.modifies[0].span;
        // Every mutable user state variable (and storage parameter of `f`) is governed by modifies.
        let mut roots: Vec<String> = self
            .c
            .state
            .iter()
            .filter(|s| !s.constant && !s.immutable && !is_builtin_state(&s.name))
            .map(|s| s.name.clone())
            .collect();
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if p.data_location == Some(ast::DataLocation::Storage) {
                let n = f.params[i].0.clone();
                if !roots.contains(&n) {
                    roots.push(n);
                }
            }
        }
        for r in roots {
            let (Some(pre), Some(post)) = (pre_env.get(&r), self.env.get(&r).cloned()) else {
                continue;
            };
            if post.t == pre.t && post.len == pre.len {
                continue;
            }
            let rpaths: Vec<&ModPath> = paths.iter().filter(|p| p.env_key == r).collect();
            if rpaths.iter().any(|p| p.segs.is_empty()) {
                continue;
            }
            let mut expected = pre.clone();
            for p in &rpaths {
                let leaf_post = self.read_mod_path(&post, &p.segs);
                expected = self.write_mod_path(&expected, &p.segs, &leaf_post);
            }
            let span = rpaths.first().map_or(default_span, |p| p.span);
            if post.t != expected.t {
                self.check(
                    &format!("(= {} {})", post.t, expected.t),
                    "function modifies storage outside its @custom:modifies clause",
                    span,
                    None,
                );
            }
            if let (Some(pl), Some(el)) = (&post.len, &expected.len)
                && pl != el
            {
                self.check(
                    &format!("(= {pl} {el})"),
                    "function modifies array length outside its @custom:modifies clause",
                    span,
                    None,
                );
            }
        }
        Ok(())
    }

    /// Havocs only the storage locations listed in `f`'s `@custom:modifies` clauses using fresh
    /// leaf values and quantifier-free `store`/struct updates.
    fn apply_modifies(&mut self, f: &'p Func<'a>) -> R<()> {
        let pre_env = self.old.clone().unwrap();
        let mut paths = vec![];
        for sp in &f.modifies {
            paths.push(self.resolve_modifies_path(sp.expr, f, &pre_env, sp.span)?);
        }
        for p in paths {
            let Some(cur) = self.env.get(&p.env_key).cloned() else { continue };
            let fresh = self.fresh_var("mod", &p.leaf_ty);
            let updated = self.write_mod_path(&cur, &p.segs, &fresh);
            let t = self.def(&p.env_key, &updated.ty.sort(), &updated.t);
            self.env.insert(p.env_key, Var { ty: updated.ty, t, len: updated.len });
        }
        Ok(())
    }

    fn exec_fn_body(&mut self, f: &'p Func<'a>, mi: usize) -> R<()> {
        let saved_scopes = std::mem::take(&mut self.local_scopes);
        let r = self.exec_fn_body_inner(f, mi);
        self.local_scopes = saved_scopes;
        r
    }

    fn exec_fn_body_inner(&mut self, f: &'p Func<'a>, mi: usize) -> R<()> {
        if mi == 0 {
            self.mem_alias_check(f)?;
        }
        let mods: Vec<&'a ast::Modifier<'a>> = f
            .item
            .header
            .modifiers
            .iter()
            .filter(|m| self.c.modifiers.contains_key(m.name.last().as_str()))
            .collect();
        if mi == 0 {
            // Memory structs and arrays are values here: refuse writes through shared ones.
            crate::memalias::check(self.prog, self.c, f, self.depth == 0 && f.is_entry())?;
        }
        if mi < mods.len() {
            let m = mods[mi];
            let mdef = self.c.modifiers[m.name.last().as_str()];
            let args: Vec<&'a Expr<'a>> = m.arguments.exprs().collect();
            // Arguments are evaluated in the function's scope; the modifier body then runs in a
            // scope of its own (its parameters and locals never shadow the function's).
            let mut vals = vec![];
            for a in args {
                vals.push(self.eval(a)?);
            }
            let fn_locals = self.split_frame_locals();
            for (p, v) in mdef.header.parameters.iter().zip(vals) {
                self.env.insert(p.name.map(|n| n.as_str().to_string()).unwrap_or_default(), v);
            }
            self.ph.push((f, mi + 1, fn_locals));
            if let Some(b) = &mdef.body {
                self.cur.push(String::new());
                let r = self.exec_block(b);
                self.cur.pop();
                r?;
            }
            let (_, _, fn_locals) = self.ph.pop().unwrap();
            self.split_frame_locals();
            self.restore_frame_locals(fn_locals);
            return Ok(());
        }
        if let Some(b) = &f.item.body {
            for ck in &f.checks {
                self.runtime_check(ck)?;
            }
            self.cur.push(f.contract.clone());
            let r = self.exec_block(b);
            self.cur.pop();
            r?;
        }
        Ok(())
    }

    /// The function `super.name(args)` at `at` runs: in a body, relative to the contract whose
    /// body runs; in a function's own spec (its requires, ensures, succeeds_if or checks, at its
    /// verification or at a call that uses them), relative to the contract declaring it.
    fn super_target(&self, name: &str, args: &[Val], at: Span) -> Option<&'p Func<'a>> {
        let c = self.c;
        let owner = self.spec.then(|| {
            c.funcs.iter().chain(c.overridden.iter()).find(|f| {
                f.requires
                    .iter()
                    .chain(&f.ensures)
                    .chain(&f.succeeds)
                    .chain(&f.checks)
                    .any(|s| s.span.contains(at) || s.expr.span.contains(at))
            })
        });
        let from = match owner.flatten() {
            Some(f) => &f.contract,
            None => self.cur.last()?,
        };
        let pos = |n: &str| c.lin.iter().position(|x| x == n);
        let here = pos(from)?;
        // as solc does, the nearest base that implements the function: an interface's or abstract
        // contract's bare declaration in between is skipped
        let defs = || {
            c.funcs
                .iter()
                .chain(c.overridden.iter())
                .filter(|f| f.name == name && f.params.len() == args.len() && f.item.body.is_some())
        };
        let best = defs().filter_map(|f| pos(&f.contract).filter(|p| *p < here)).max()?;
        let cands: Vec<&'p Func<'a>> = defs().filter(|f| pos(&f.contract) == Some(best)).collect();
        pick_in(cands, args)
    }

    // ---------------------------------------------------------------- statements
    fn record_local_decl(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        let Some(scope) = self.local_scopes.last_mut() else {
            return;
        };
        if scope.iter().any(|s| s.name == name) {
            return;
        }
        scope.push(SavedLocal {
            name: name.to_string(),
            env: self.env.get(name).cloned(),
            alias: self.aliases.get(name).copied(),
            slocal: self.slocals.get(name).cloned(),
            alias_env: self.alias_env.get(name).cloned(),
            alias_owner: self.alias_owner.get(name).copied(),
            raw_enum: self.raw_enums.contains(name),
        });
    }

    fn in_scope(&mut self, f: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        self.local_scopes.push(vec![]);
        let res = f(self);
        let saved = self.local_scopes.pop().unwrap_or_default();
        for s in saved.into_iter().rev() {
            match s.env {
                Some(x) => {
                    self.env.insert(s.name.clone(), x);
                }
                None => {
                    self.env.remove(&s.name);
                }
            }
            match s.alias {
                Some(x) => {
                    self.aliases.insert(s.name.clone(), x);
                }
                None => {
                    self.aliases.remove(&s.name);
                }
            }
            match s.slocal {
                Some(x) => {
                    self.slocals.insert(s.name.clone(), x);
                }
                None => {
                    self.slocals.remove(&s.name);
                }
            }
            match s.alias_env {
                Some(x) => {
                    self.alias_env.insert(s.name.clone(), x);
                }
                None => {
                    self.alias_env.remove(&s.name);
                }
            }
            match s.alias_owner {
                Some(x) => {
                    self.alias_owner.insert(s.name.clone(), x);
                }
                None => {
                    self.alias_owner.remove(&s.name);
                }
            }
            if s.raw_enum {
                self.raw_enums.insert(s.name);
            } else {
                self.raw_enums.remove(&s.name);
            }
        }
        res
    }

    fn exec_block(&mut self, b: &'a ast::Block<'a>) -> R<()> {
        for s in b.stmts.iter() {
            if self.guard == "false" {
                break;
            }
            self.exec_stmt(s)?;
        }
        if self.guard != "false"
            && let Some(specs) = self.prog.block_tail.get(&b.span)
        {
            for (tag, sp) in specs {
                match tag.as_str() {
                    "assert" => {
                        let saved_guard = self.guard.clone();
                        let v = self.eval_spec(sp.expr)?;
                        self.check(&v.t, "assertion failed", sp.span, Some(sp));
                        self.guard = saved_guard;
                        self.assume(&v.t);
                    }
                    "ghost" => {
                        self.eval_spec(sp.expr)?;
                    }
                    _ => {
                        let v = self.eval_spec(sp.expr)?;
                        self.assume(&v.t);
                    }
                }
            }
        }
        Ok(())
    }

    fn stmt_specs(&self, s: &Stmt<'a>, tag: &str) -> Vec<&'p Spec<'a>> {
        self.prog
            .stmt_specs
            .get(&s.span)
            .map(|v| v.iter().filter(|(t, _)| t == tag).map(|(_, s)| s).collect())
            .unwrap_or_default()
    }

    fn exec_stmt(&mut self, s: &'a Stmt<'a>) -> R<()> {
        let prog = self.prog;
        if let Some(specs) = prog.stmt_specs.get(&s.span) {
            for (tag, sp) in specs {
                match tag.as_str() {
                    "assert" => {
                        let saved_guard = self.guard.clone();
                        let v = self.eval_spec(sp.expr)?;
                        self.check(&v.t, "assertion failed", sp.span, Some(sp));
                        self.guard = saved_guard;
                        self.assume(&v.t);
                    }
                    "assume" => {
                        let v = self.eval_spec(sp.expr)?;
                        self.assume(&v.t);
                    }
                    "ghost" => {
                        self.eval_spec(sp.expr)?;
                    }
                    "check" => self.runtime_check(sp)?,
                    "use" => self.use_lemma(sp)?,
                    "reveal" => self.reveal(sp)?,
                    "broadcast-use" => {
                        let mut lemmas = vec![];
                        broadcast::resolve(self.prog, self.c, &sp.text, sp.span, &mut lemmas)?;
                        self.broadcast(lemmas, false)?;
                    }
                    _ => {}
                }
            }
        }
        match &s.kind {
            StmtKind::DeclSingle(v)
                if v.data_location == Some(ast::DataLocation::Storage)
                    && v.initializer.as_ref().is_some_and(|i| {
                        matches!(
                            i.peel_parens().kind,
                            ExprKind::Ident(_) | ExprKind::Index(..) | ExprKind::Member(..)
                        )
                    }) =>
            {
                let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                let init: &'a Expr<'a> = v.initializer.as_deref().unwrap();
                // A storage pointer: reads and writes go to the aliased location, whose index
                // values are fixed where the pointer is bound.
                let cap;
                let owner;
                let init = match &init.peel_parens().kind {
                    ExprKind::Ident(i) => {
                        cap = self.alias_env.get(i.as_str()).cloned();
                        owner = self.alias_owner.get(i.as_str()).copied();
                        self.aliases.get(i.as_str()).copied().unwrap_or(init)
                    }
                    _ => {
                        cap = self.index_capture(init)?;
                        owner = None;
                        init
                    }
                };
                let ty = self.ty_of_decl(&v.ty);
                self.record_local_decl(&name);
                self.env.remove(&name);
                self.slocals.insert(name.clone(), ty);
                match cap {
                    Some(c) => self.alias_env.insert(name.clone(), c),
                    None => self.alias_env.remove(&name),
                };
                match owner {
                    Some(o) => self.alias_owner.insert(name.clone(), o),
                    None => self.alias_owner.remove(&name),
                };
                self.aliases.insert(name, init);
            }
            StmtKind::DeclSingle(v)
                if v.data_location == Some(ast::DataLocation::Storage)
                    && v.initializer
                        .as_ref()
                        .is_some_and(|i| matches!(i.peel_parens().kind, ExprKind::Call(..))) =>
            {
                // a function returning a storage pointer: follow the location it returns,
                // with the callee's index values captured at the call
                let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                self.ret_alias = None;
                self.eval_multi(v.initializer.as_deref().unwrap())?;
                let Some((t, env, owner)) = self.ret_alias.take() else {
                    return Err((
                        s.span,
                        format!(
                            "storage pointer `{name}` from a call whose result we cannot follow"
                        ),
                    ));
                };
                let ty = self.ty_of_decl(&v.ty);
                self.record_local_decl(&name);
                self.env.remove(&name);
                self.slocals.insert(name.clone(), ty);
                self.alias_env.insert(name.clone(), env);
                match owner {
                    Some(o) => self.alias_owner.insert(name.clone(), o),
                    None => self.alias_owner.remove(&name),
                };
                self.aliases.insert(name, t);
            }
            StmtKind::DeclSingle(v) if v.data_location == Some(ast::DataLocation::Storage) => {
                let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                if v.initializer.is_some() {
                    return Err((
                        s.span,
                        format!(
                            "storage pointer `{name}` from a function call or conditional is not supported (writes through it would not be tracked)"
                        ),
                    ));
                }
                let ty = self.ty_of_decl(&v.ty);
                self.record_local_decl(&name);
                self.env.remove(&name);
                self.clear_storage_local(&name);
                self.slocals.insert(name, ty);
            }
            StmtKind::DeclMulti(vars, _)
                if vars.iter().any(|v| {
                    v.as_ref()
                        .unspan()
                        .is_some_and(|v| v.data_location == Some(ast::DataLocation::Storage))
                }) =>
            {
                return Err((s.span, "storage pointers from a tuple are not supported".into()));
            }
            StmtKind::DeclSingle(v) => {
                let ty = self.ty_of_decl(&v.ty);
                let val = match &v.initializer {
                    Some(i) => self.eval(i)?,
                    None => self.zero_var(&ty),
                };
                let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                self.record_local_decl(&name);
                self.clear_storage_local(&name);
                self.bind(&name, ty, val);
            }
            StmtKind::DeclMulti(vars, e) => {
                let vals = self.eval_multi(e)?;
                for (v, val) in vars.iter().zip(vals) {
                    if let Some(v) = v.as_ref().unspan() {
                        let ty = self.ty_of_decl(&v.ty);
                        let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                        self.record_local_decl(&name);
                        self.clear_storage_local(&name);
                        self.bind(&name, ty, val);
                    }
                }
            }
            StmtKind::Expr(e) => {
                self.eval_multi(e)?;
            }
            StmtKind::Block(b) => self.in_scope(|vc| vc.exec_block(b))?,
            StmtKind::UncheckedBlock(b) => {
                let u = self.unchecked;
                self.unchecked = true;
                let r = self.in_scope(|vc| vc.exec_block(b));
                self.unchecked = u;
                r?;
            }
            StmtKind::If(c, a, b) => {
                let cv = self.eval(c)?;
                if !self.spec
                    && self.loops.is_empty()
                    && self.splits.len() < 32
                    && cv.t.len() < 2000
                    && cv.t != "true"
                    && cv.t != "false"
                    && !self.splits.contains(&cv.t)
                {
                    self.splits.push(cv.t.clone());
                }
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                self.assume(&cv.t);
                self.exec_stmt(a)?;
                let s1 = (
                    std::mem::replace(&mut self.guard, g0),
                    std::mem::replace(&mut self.env, env0),
                );
                self.assume(&format!("(not {})", cv.t));
                if let Some(b) = b {
                    self.exec_stmt(b)?;
                }
                let s2 = (self.guard.clone(), self.env.clone());
                let (g, e) = self.merge(vec![s1, s2]);
                self.guard = g;
                self.env = e;
            }
            StmtKind::While(c, body) => self.exec_loop(s, Some(c), None, body)?,
            StmtKind::For { init, cond, next, body } => {
                self.in_scope(|vc| {
                    if let Some(i) = init {
                        vc.exec_stmt(i)?;
                    }
                    vc.exec_loop(s, cond.as_deref(), next.as_deref(), body)
                })?;
            }
            StmtKind::Return(e) => {
                let rets = self.frames.last().map(|f| f.rets.clone()).unwrap_or_default();
                if let Some(e) = e {
                    if let [(n, _)] = &rets[..]
                        && self.slocals.contains_key(n)
                    {
                        let r = e.peel_parens();
                        let (target, cap, owner) = match &r.kind {
                            ExprKind::Ident(j) if self.aliases.contains_key(j.as_str()) => (
                                self.aliases[j.as_str()],
                                self.alias_env.get(j.as_str()).cloned(),
                                self.alias_owner.get(j.as_str()).copied(),
                            ),
                            ExprKind::Ident(_) | ExprKind::Index(..) | ExprKind::Member(..) => {
                                (r, self.index_capture(r)?, None)
                            }
                            ExprKind::Call(..) => {
                                self.ret_alias = None;
                                self.eval_multi(r)?;
                                let Some((t, env, owner)) = self.ret_alias.take() else {
                                    return Err((
                                        s.span,
                                        format!(
                                            "storage return `{n}` from a call whose result we cannot follow"
                                        ),
                                    ));
                                };
                                (t, Some(env), owner)
                            }
                            _ => {
                                return Err((
                                    s.span,
                                    format!("storage return `{n}` from an unsupported expression"),
                                ));
                            }
                        };
                        self.aliases.insert(n.clone(), target);
                        match cap {
                            Some(c) => self.alias_env.insert(n.clone(), c),
                            None => self.alias_env.remove(n),
                        };
                        match owner {
                            Some(o) => self.alias_owner.insert(n.clone(), o),
                            None => self.alias_owner.remove(n),
                        };
                    } else {
                        let vals = self.eval_multi(e)?;
                        for ((n, ty), v) in rets.iter().zip(vals) {
                            let v = Self::coerce(ty, v);
                            self.env.insert(n.clone(), Var { ty: ty.clone(), t: v.t, len: v.len });
                        }
                    }
                }
                let st = (self.guard.clone(), self.env.clone());
                self.frames.last_mut().unwrap().exits.push(st);
                self.guard = "false".into();
            }
            StmtKind::Revert(..) => {
                self.reverts_if("true");
                self.guard = "false".into();
            }
            StmtKind::Emit(_, args) => {
                for a in args.exprs() {
                    self.eval(a)?;
                }
            }
            StmtKind::Break => {
                let st = (self.guard.clone(), self.env.clone());
                self.loops
                    .last_mut()
                    .ok_or((s.span, "break outside loop".to_string()))?
                    .breaks
                    .push(st);
                self.guard = "false".into();
            }
            StmtKind::Continue => {
                let st = (self.guard.clone(), self.env.clone());
                self.loops
                    .last_mut()
                    .ok_or((s.span, "continue outside loop".to_string()))?
                    .conts
                    .push(st);
                self.guard = "false".into();
            }
            StmtKind::Placeholder => {
                let (f, i, fn_locals) =
                    self.ph.pop().ok_or((s.span, "placeholder outside modifier".to_string()))?;
                let mod_locals = self.split_frame_locals();
                self.restore_frame_locals(fn_locals);
                self.frames.push(Frame { rets: f.rets.clone(), exits: vec![] });
                self.exec_fn_body(f, i)?;
                let fr = self.frames.pop().unwrap();
                let mut st = fr.exits;
                st.push((self.guard.clone(), self.env.clone()));
                let (g, e) = self.merge(st);
                self.guard = g;
                self.env = e;
                let fn_locals = self.split_frame_locals();
                self.restore_frame_locals(mod_locals);
                self.ph.push((f, i, fn_locals));
            }
            StmtKind::Assembly(a) => self.exec_asm(a, s.span)?,
            StmtKind::Try(t) => {
                // Arguments, target and call options evaluate before the call (outside the try:
                // any revert or side effect there happens before branching). For a high-level call,
                // solc also checks code existence outside the try, and the CALL itself runs (and
                // increments call counters) before failing into catch. On a callee revert, storage
                // and ETH balance changes roll back, so catch resumes from `ctx.catch_state` (the
                // post-pre-call state with updated call counters, before value debit and havoc).
                let sel = self.decl("try_path", &Ty::Uint(8));
                let catch_all = t.clauses.iter().skip(1).any(|c| c.name.is_none());
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                let mut states = vec![];
                let saved_try = self.try_ctx.replace(TryCtx {
                    span: t.expr.peel_parens().span,
                    sel: sel.clone(),
                    catch_all,
                    catch_state: None,
                });
                let vals = self.eval_multi(t.expr);
                let ctx = self.try_ctx.take().unwrap();
                self.try_ctx = saved_try;
                let vals = vals?;
                if ctx.catch_state.is_none() {
                    self.assume(&format!("(= {sel} 0)"));
                }
                if let Some(c) = t.clauses.first() {
                    self.in_scope(|vc| {
                        for (p, val) in c.args.iter().zip(vals) {
                            if let Some(n) = p.name {
                                let ty = vc.ty_of_decl(&p.ty);
                                vc.record_local_decl(n.as_str());
                                vc.bind(n.as_str(), ty, val);
                            }
                        }
                        vc.exec_block(&c.block)
                    })?;
                }
                let (gc, envc) = ctx.catch_state.unwrap_or((g0, env0));
                states.push((
                    std::mem::replace(&mut self.guard, gc.clone()),
                    std::mem::replace(&mut self.env, envc.clone()),
                ));
                for (i, c) in t.clauses.iter().enumerate().skip(1) {
                    self.assume(&format!("(= {sel} {i})"));
                    self.in_scope(|vc| {
                        for p in c.args.iter() {
                            if let Some(n) = p.name {
                                let ty = vc.ty_of_decl(&p.ty);
                                let v = vc.fresh_var(n.as_str(), &ty);
                                vc.record_local_decl(n.as_str());
                                vc.bind(n.as_str(), ty, v);
                            }
                        }
                        vc.exec_block(&c.block)
                    })?;
                    states.push((
                        std::mem::replace(&mut self.guard, gc.clone()),
                        std::mem::replace(&mut self.env, envc.clone()),
                    ));
                }
                let (g, e) = self.merge(states);
                self.guard = g;
                self.env = e;
            }
            StmtKind::DoWhile(..) => {
                return Err((s.span, "do-while is not supported (use while)".into()));
            }
        }
        Ok(())
    }

    /// Remove and return the local (non-state, non-environment) bindings of `env`.
    fn split_locals(&mut self) -> Env {
        let c = self.c;
        let keys: Vec<String> = self
            .env
            .keys()
            .filter(|k| !(k.contains('.') || *k == "this" || c.state.iter().any(|s| &s.name == *k)))
            .cloned()
            .collect();
        keys.into_iter()
            .map(|k| {
                let v = self.env.remove(&k).unwrap();
                (k, v)
            })
            .collect()
    }

    /// Remove and return all frame-local bindings (locals in `env`, storage pointers/aliases, and
    /// raw-enum flags) so modifiers and function bodies run in isolated lexical scopes.
    fn split_frame_locals(&mut self) -> FrameLocals<'p, 'a> {
        FrameLocals {
            env: self.split_locals(),
            aliases: std::mem::take(&mut self.aliases),
            slocals: std::mem::take(&mut self.slocals),
            alias_env: std::mem::take(&mut self.alias_env),
            alias_owner: std::mem::take(&mut self.alias_owner),
            raw_enums: std::mem::take(&mut self.raw_enums),
        }
    }

    fn restore_frame_locals(&mut self, locals: FrameLocals<'p, 'a>) {
        self.env.extend(locals.env);
        self.aliases = locals.aliases;
        self.slocals = locals.slocals;
        self.alias_env = locals.alias_env;
        self.alias_owner = locals.alias_owner;
        self.raw_enums = locals.raw_enums;
    }

    fn clear_storage_local(&mut self, name: &str) {
        self.aliases.remove(name);
        self.slocals.remove(name);
        self.alias_env.remove(name);
        self.alias_owner.remove(name);
    }

    fn bind(&mut self, name: &str, ty: Ty, val: Val) {
        let val = Self::coerce(&ty, val);
        let t = self.def(name, &ty.sort(), &val.t);
        let len = val.len.map(|l| self.def(&format!("{name}.length"), "Int", &l));
        let len = if let Ty::Arr(..) = ty {
            Some(match len {
                Some(l) => l,
                None => self.arr_len(&ty),
            })
        } else {
            len
        };
        self.env.insert(name.to_string(), Var { ty, t, len });
    }

    fn ty_of_decl(&self, t: &'a ast::Type<'a>) -> Ty {
        ty_of(self.prog, Some(self.c), t)
    }

    pub(super) fn loop_target_paths(
        &self,
        body: &'a Stmt<'a>,
        next: Option<&'a Expr<'a>>,
    ) -> FieldModset {
        let mut out = FieldModset::new();
        let mut all_state = false;
        let visit = |e: &'a Expr<'a>, out: &mut FieldModset, all: &mut bool| {
            walk::sub_exprs(e, &mut |x| {
                self.effects(x, self.c, out, all, &mut FxHashSet::default())
            });
        };
        if let Some(n) = next {
            visit(n, &mut out, &mut all_state);
        }
        walk::all_stmts(body, &mut |s| {
            walk::stmt_exprs(s, &mut |e| visit(e, &mut out, &mut all_state));
            if let StmtKind::Assembly(a) = &s.kind {
                let mut asm_out = BTreeSet::new();
                yul::asm_effects(
                    &a.block,
                    &mut asm_out,
                    &mut all_state,
                    self.lock_modset.get(),
                    &FxHashSet::default(),
                );
                if asm_out.contains("__raw") {
                    asm_out.extend(self.slot_taken.iter().cloned());
                }
                for n in asm_out {
                    merge_field(&mut out, n, None);
                }
            }
            if let Some(specs) = self.prog.stmt_specs.get(&s.span) {
                for (tag, sp) in specs {
                    if tag == "ghost" {
                        visit(sp.expr, &mut out, &mut all_state);
                    }
                }
            }
            if let StmtKind::Block(bl) | StmtKind::UncheckedBlock(bl) = &s.kind
                && let Some(specs) = self.prog.block_tail.get(&bl.span)
            {
                for (tag, sp) in specs {
                    if tag == "ghost" {
                        visit(sp.expr, &mut out, &mut all_state);
                    }
                }
            }
        });
        let mut al = self.alias_paths(&[body], &[], self.c);
        for (k, v) in &self.aliases {
            al.entry(k.clone())
                .or_insert_with(|| self.lval_storage_paths(v, self.c, &mut FxHashSet::default()));
        }
        let mut out = Self::expand_paths(out, &al);
        if out.remove("*").is_some() {
            all_state = true;
        }
        if all_state {
            for sv in self.c.state.iter().filter(|s| !s.constant && !s.immutable) {
                merge_field(&mut out, sv.name.clone(), None);
            }
        }
        out.into_iter().filter(|(n, _)| self.env.contains_key(n)).collect()
    }

    /// Syntactic write effects of one expression node (names may be locals, params or storage
    /// aliases; callers expand aliases and filter to state).
    fn effects(
        &self,
        e: &'a Expr<'a>,
        owner: &'p Contract<'a>,
        out: &mut FieldModset,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        match &e.kind {
            ExprKind::Assign(l, ..) => {
                for (r, f) in self.lval_storage_paths(l, owner, &mut FxHashSet::default()) {
                    merge_field(out, r, f);
                }
            }
            ExprKind::Unary(op, x) if op.kind.has_side_effects() => {
                for (r, f) in self.lval_storage_paths(x, owner, &mut FxHashSet::default()) {
                    merge_field(out, r, f);
                }
            }
            ExprKind::Delete(x) => {
                for (r, f) in self.lval_storage_paths(x, owner, &mut FxHashSet::default()) {
                    merge_field(out, r, f);
                }
            }
            ExprKind::Call(callee, args) => {
                let callee = match &callee.kind {
                    ExprKind::CallOptions(c, opts) => {
                        if opts.iter().any(|o| o.name.name == sym::value) {
                            merge_field(out, "__balance".into(), None);
                        }
                        c
                    }
                    _ => callee,
                };
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                match &callee.kind {
                    ExprKind::New(t) => {
                        merge_field(out, "__created".into(), None);
                        // contract creation runs outside code
                        if matches!(t.kind, ast::TypeKind::Custom(_)) && !self.lock_modset.get() {
                            *all = true;
                        }
                    }
                    ExprKind::Ident(id) => {
                        let n = id.as_str();
                        let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
                        let named: Vec<&'p Func<'a>> = owner
                            .funcs
                            .iter()
                            .chain(free)
                            .filter(|f| f.name == n && f.params.len() == argv.len())
                            .collect();
                        if named.is_empty() && !self.names_no_pointer(n) {
                            // a function pointer: any function it may hold
                            self.ptr_call_effects(&argv, owner, out, all, seen);
                        }
                        for f in named {
                            self.call_effects(f, &argv, owner, out, all, seen);
                        }
                    }
                    ExprKind::Member(base, m) => {
                        let m = m.as_str();
                        if m == "push" || m == "pop" {
                            for (r, f) in
                                self.lval_storage_paths(base, owner, &mut FxHashSet::default())
                            {
                                merge_field(out, r, f);
                            }
                            return;
                        }
                        if m == "transfer" || m == "send" {
                            merge_field(out, "__balance".into(), None);
                        }
                        if let ExprKind::Member(b2, un) = &base.peel_parens().kind
                            && let ExprKind::Ident(o) = &b2.peel_parens().kind
                            && (m == "wrap" || m == "unwrap")
                            && self
                                .prog
                                .resolve_udvt(Some(owner), Some(o.as_str()), un.as_str())
                                .is_some()
                        {
                            return;
                        }
                        if let ExprKind::Ident(b) = &base.kind {
                            let b = b.as_str();
                            if b == "abi" || self.prog.resolve_udvt(Some(owner), None, b).is_some()
                            {
                                return;
                            }
                            if b == "super" {
                                // any implementation super may reach (over-approximation); a
                                // bare declaration is never the target
                                for f in self.c.funcs.iter().chain(self.c.overridden.iter()).filter(
                                    |f| {
                                        f.name == m
                                            && f.params.len() == argv.len()
                                            && f.item.body.is_some()
                                    },
                                ) {
                                    self.call_effects(f, &argv, owner, out, all, seen);
                                }
                                return;
                            }
                            if let Some(lib) = self
                                .prog
                                .contract(b)
                                .filter(|c| c.kind == ast::ContractKind::Library)
                            {
                                for f in lib
                                    .funcs
                                    .iter()
                                    .filter(|f| f.name == m && f.params.len() == argv.len())
                                {
                                    self.call_effects(f, &argv, owner, out, all, seen);
                                }
                                return;
                            }
                            // Explicit base-contract call (`Base.fn(...)`).
                            let base_fns: Vec<&'p Func<'a>> = self
                                .c
                                .funcs
                                .iter()
                                .chain(self.c.overridden.iter())
                                .filter(|f| {
                                    f.contract == b && f.name == m && f.params.len() == argv.len()
                                })
                                .collect();
                            if !base_fns.is_empty() {
                                for f in base_fns {
                                    self.call_effects(f, &argv, owner, out, all, seen);
                                }
                                return;
                            }
                        }
                        if let Some((_, f)) = self.prog.using_fn(m, argv.len()) {
                            let mut a2: Vec<&'a Expr<'a>> = vec![&**base];
                            a2.extend(argv.iter().copied());
                            self.call_effects(f, &a2, owner, out, all, seen);
                            return;
                        }
                        if self.static_member(m) {
                            if !matches!(
                                m,
                                "transfer"
                                    | "send"
                                    | "encode"
                                    | "encodePacked"
                                    | "encodeWithSelector"
                                    | "encodeWithSignature"
                                    | "encodeCall"
                                    | "decode"
                                    | "concat"
                            ) {
                                merge_field(out, "__staticcalls".into(), None);
                                merge_field(out, "__selector_calls".into(), None);
                            }
                        } else if !self.lock_modset.get() {
                            *all = true;
                        }
                    }
                    // a call through a pointer some expression computes
                    ExprKind::Call(..)
                    | ExprKind::Index(..)
                    | ExprKind::Ternary(..)
                    | ExprKind::Tuple(..) => self.ptr_call_effects(&argv, owner, out, all, seen),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Whether calling `n(..)` is no call through a function pointer: a builtin, a type
    /// conversion or a struct, event or error constructor.
    fn names_no_pointer(&self, n: &str) -> bool {
        const BUILTINS: &[&str] = &[
            "require",
            "assert",
            "revert",
            "keccak256",
            "sha256",
            "ripemd160",
            "ecrecover",
            "addmod",
            "mulmod",
            "gasleft",
            "blockhash",
            "blobhash",
            "selfdestruct",
            "old",
            "__implies",
            "payable",
        ];
        BUILTINS.contains(&n)
            || n.starts_with("__q")
            || self.prog.resolve_struct(Some(self.c), None, n).is_some()
            || self.prog.contract(n).is_some()
            || self.prog.resolve_enum(Some(self.c), None, n).is_some()
            || self.prog.resolve_udvt(Some(self.c), None, n).is_some()
            || self.prog.error_names.contains(n)
    }

    /// What a call through a function pointer may write: what any internal function of its
    /// arity may (a pointer holds only functions of the program, else the call fails).
    fn ptr_call_effects(
        &self,
        argv: &[&'a Expr<'a>],
        owner: &'p Contract<'a>,
        out: &mut FieldModset,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        let libs = self.prog.contracts.iter().filter(|c| c.kind == ast::ContractKind::Library);
        let fs: Vec<&'p Func<'a>> = self
            .c
            .funcs
            .iter()
            .chain(libs.flat_map(|c| c.funcs.iter()))
            .filter(|f| f.params.len() == argv.len() && !f.item.kind.is_modifier())
            .collect();
        for f in fs {
            self.call_effects(f, argv, owner, out, all, seen);
        }
    }

    fn call_effects(
        &self,
        f: &'p Func<'a>,
        args: &[&'a Expr<'a>],
        owner: &'p Contract<'a>,
        out: &mut FieldModset,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        // A memory object passed by reference: what the callee writes through its parameter the
        // caller sees through its own name, so a loop that makes the call changes that name.
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if Self::mem_ref_param(p, &f.params[i].1)
                && self.mem_param_written(f, &f.params[i].0)
                && let Some(a) = args.get(i)
            {
                let roots = walk::root(a);
                let mut w = self.mem_call_writes.borrow_mut();
                for r in &roots {
                    w.push((f.name.clone(), r.clone()));
                }
                for r in roots {
                    merge_field(out, r, None);
                }
            }
        }
        match self.modset_paths_raw(f, seen) {
            None => *all = true,
            Some(raw) => {
                for (i, p) in f.item.header.parameters.iter().enumerate() {
                    if p.data_location == Some(ast::DataLocation::Storage)
                        && let Some(pflds) = raw.get(&f.params[i].0)
                        && let Some(a) = args.get(i)
                    {
                        for (r, of) in self.lval_storage_paths(a, owner, &mut FxHashSet::default())
                        {
                            match (of, pflds) {
                                (Some(of), _) => merge_field(out, r, Some(of)),
                                (None, None) => merge_field(out, r, None),
                                (None, Some(infs)) => {
                                    for inf in infs {
                                        merge_field(out, r.clone(), Some(inf.clone()));
                                    }
                                }
                            }
                        }
                    }
                }
                let state: FxHashSet<&str> =
                    self.host.state.iter().map(|s| s.name.as_str()).collect();
                for (n, flds) in raw {
                    if state.contains(n.as_str()) {
                        match flds {
                            None => merge_field(out, n, None),
                            Some(fs) => {
                                for f in fs {
                                    merge_field(out, n.clone(), Some(f));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Root state/local names an lvalue or storage-pointer expression may refer to, following
    /// ERC-7201 getters, storage-returning helpers, and library slot accessors.
    /// Returns `["*"]` when a call's storage target cannot be resolved statically.
    fn lval_roots(
        &self,
        e: &'a Expr<'a>,
        owner: &'p Contract<'a>,
        seen: &mut FxHashSet<String>,
    ) -> Vec<String> {
        self.lval_storage_paths(e, owner, seen).into_iter().map(|(r, _)| r).collect()
    }

    /// Resolves the storage `(root, top_level_field)` paths returned by a function with a storage
    /// return.
    fn storage_return_paths(
        &self,
        f: &'p Func<'a>,
        owner: &'p Contract<'a>,
        seen: &mut FxHashSet<String>,
    ) -> Vec<(String, Option<String>)> {
        let Some(body) = &f.item.body else {
            return vec![("*".into(), None)];
        };
        let stmts: Vec<&'a Stmt<'a>> = body.stmts.iter().collect();
        let sret: Vec<String> = f
            .item
            .header
            .returns()
            .iter()
            .zip(&f.rets)
            .filter(|(p, _)| p.data_location == Some(ast::DataLocation::Storage))
            .map(|(_, (n, _))| n.clone())
            .collect();
        let al = self.alias_paths(&stmts, &sret, owner);
        let mut raw = FieldModset::new();
        for n in &sret {
            if al.contains_key(n) {
                merge_field(&mut raw, n.clone(), None);
            }
        }
        for s in &stmts {
            walk::all_stmts(s, &mut |st| {
                if let StmtKind::Return(Some(e)) = &st.kind {
                    let ps = self.lval_storage_paths(e, owner, seen);
                    if ps.is_empty() {
                        merge_field(&mut raw, "*".into(), None);
                    } else {
                        for (r, fld) in ps {
                            merge_field(&mut raw, r, fld);
                        }
                    }
                }
            });
        }
        let expanded = Self::expand_paths(raw, &al);
        if expanded.is_empty() {
            return vec![("*".into(), None)];
        }
        let state: FxHashSet<&str> = self.host.state.iter().map(|s| s.name.as_str()).collect();
        if expanded.keys().any(|n| n == "*" || !state.contains(n.as_str())) {
            vec![("*".into(), None)]
        } else {
            let mut out = vec![];
            for (r, flds) in expanded {
                match flds {
                    None => out.push((r, None)),
                    Some(fs) => {
                        for f in fs {
                            out.push((r.clone(), Some(f)));
                        }
                    }
                }
            }
            out
        }
    }

    /// Storage-pointer locals declared in these statements: name -> `(root, top_level_field)`
    /// paths it points into. `extra`: storage-located return variables. A pointer from something
    /// we cannot trace points at `("*", None)`: anything.
    fn alias_paths(
        &self,
        stmts: &[&'a Stmt<'a>],
        extra: &[String],
        owner: &'p Contract<'a>,
    ) -> FxHashMap<String, Vec<(String, Option<String>)>> {
        let paths = |e: &'a Expr<'a>| -> Vec<(String, Option<String>)> {
            let p = self.lval_storage_paths(e, owner, &mut FxHashSet::default());
            if p.is_empty() { vec![("*".to_string(), None)] } else { p }
        };
        let mut m: FxHashMap<String, Vec<(String, Option<String>)>> = FxHashMap::default();
        let mut names: FxHashSet<String> = extra.iter().cloned().collect();
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && v.data_location == Some(ast::DataLocation::Storage)
                    && let Some(n) = v.name
                {
                    names.insert(n.as_str().to_string());
                    let r = v.initializer.as_deref().map(paths).unwrap_or_default();
                    m.entry(n.as_str().to_string()).or_default().extend(r);
                }
            });
        }
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        if let ExprKind::Assign(l, None, r) = &x.kind
                            && let ExprKind::Ident(i) = &l.peel_parens().kind
                            && names.contains(i.as_str())
                        {
                            m.entry(i.as_str().to_string()).or_default().extend(paths(r));
                        }
                    })
                });
                if let StmtKind::Assembly(a) = &s.kind {
                    for st in a.block.stmts.iter() {
                        if let solar_parse::ast::yul::StmtKind::AssignSingle(p, _) = &st.kind
                            && let [v, field] = p.segments()
                            && field.name == sym::slot
                            && names.contains(v.as_str())
                        {
                            m.entry(v.as_str().to_string())
                                .or_default()
                                .push(("*".to_string(), None));
                        }
                    }
                }
            });
        }
        m
    }

    fn expand_paths(
        paths: FieldModset,
        al: &FxHashMap<String, Vec<(String, Option<String>)>>,
    ) -> FieldModset {
        let mut out = FieldModset::new();
        let mut work: Vec<(String, Option<String>)> = vec![];
        for (n, flds) in paths {
            match flds {
                None => work.push((n, None)),
                Some(fs) => {
                    for f in fs {
                        work.push((n.clone(), Some(f)));
                    }
                }
            }
        }
        let mut seen: FxHashSet<(String, Option<String>)> = FxHashSet::default();
        while let Some((n, fld)) = work.pop() {
            if !seen.insert((n.clone(), fld.clone())) {
                continue;
            }
            match al.get(&n) {
                Some(targets) if !targets.is_empty() => {
                    for (tr, tf) in targets {
                        let combined =
                            if tr == "*" { None } else { tf.clone().or_else(|| fld.clone()) };
                        work.push((tr.clone(), combined));
                    }
                }
                Some(_) => merge_field(&mut out, "*".into(), None),
                None => merge_field(&mut out, n, fld),
            }
        }
        out
    }

    fn static_member(&self, m: &str) -> bool {
        if [
            "transfer",
            "send",
            "encode",
            "encodePacked",
            "encodeWithSelector",
            "decode",
            "staticcall",
        ]
        .contains(&m)
        {
            return true;
        }
        let mut found = false;
        for c in &self.prog.contracts {
            for f in &c.funcs {
                if f.name == m {
                    if !f.is_static() {
                        return false;
                    }
                    found = true;
                }
            }
        }
        found
    }

    /// What a call to `f` may write when this contract's reentrancy lock is held at the call and
    /// `f` never touches the lock: its own writes, with its external calls reaching only the entry
    /// points that stay callable under the lock, and so whatever those may write. None when the
    /// lock isn't known to be held, `f` reaches the lock, or some write set is unknown.
    fn modset_under_lock(
        &mut self,
        f: &'p Func<'a>,
    ) -> Option<(FieldModset, Option<BTreeSet<String>>)> {
        if self.spec || self.c.lock.is_none() || !self.lock_held() {
            return None;
        }
        let names: FxHashSet<String> = match &self.c.lock_expr {
            Some(_) => self.lock_names(),
            None => self.c.lock.iter().map(|(g, _)| g.clone()).collect(),
        };
        if self.reaches_names(self.fn_stmts(f), &names, &mut FxHashSet::default()) {
            return None;
        }
        // whether f can call out at all: its plain write set is unknown only through such calls
        let calls_out = self.modset(f, &mut FxHashSet::default()).is_none();
        self.lock_modset.set(true);
        let own = self.modset_paths(f, &mut FxHashSet::default());
        let mut out = own.clone();
        if calls_out && out.is_some() {
            let open: Vec<&'p Func<'a>> =
                self.c.funcs.iter().filter(|g| self.lock_open(g)).collect();
            let mut seen = FxHashSet::default();
            for g in open {
                match (self.modset_paths(g, &mut seen), out.as_mut()) {
                    (Some(m), Some(o)) => merge_modsets(o, m),
                    _ => out = None,
                }
            }
        }
        self.lock_modset.set(false);
        let (own, out) = (own?, out?);
        // the lock's own state is never written under it: f doesn't reach it, and the open entry
        // points don't either
        let mut out: FieldModset = out.into_iter().filter(|(n, _)| !names.contains(n)).collect();
        // outside code changes these whether or not the lock is held: it can force ETH on us
        // (selfdestruct), and deploy or destroy code anywhere; and f's own calls still update
        // this frame's built-in call ghosts.
        if calls_out {
            merge_field(&mut out, "__balance".to_string(), None);
            merge_field(&mut out, "__code_epoch".to_string(), None);
            for k in crate::prog::CALL_GHOSTS {
                merge_field(&mut out, k.to_string(), None);
            }
        }
        // invariants f's own writes can't touch hold afterwards when f calls out: f's proof
        // checks them before each of its calls, the open entry points keep them, and nothing after
        // the last call writes what they read
        // without a call out, the open entry points never run, so nothing new holds afterwards
        let keep = if calls_out { Some(own.into_keys().collect()) } else { None };
        Some((out, keep))
    }

    /// The state variables a spec expression reads.
    fn spec_state_names(&self, e: &'a Expr<'a>) -> FxHashSet<String> {
        let mut out = FxHashSet::default();
        walk::sub_exprs(e, &mut |x| {
            if let ExprKind::Ident(i) = &x.kind
                && self.c.state.iter().any(|s| s.name == i.as_str())
            {
                out.insert(i.as_str().to_string());
            }
        });
        out
    }

    /// State variables a function may write; None = anything (external calls).
    fn modset(&self, f: &'p Func<'a>, seen: &mut FxHashSet<String>) -> Option<BTreeSet<String>> {
        self.modset_paths(f, seen).map(|m| m.into_keys().collect())
    }

    /// State variables (and top-level struct fields) a function may write; None = anything.
    fn modset_paths(&self, f: &'p Func<'a>, seen: &mut FxHashSet<String>) -> Option<FieldModset> {
        let raw = self.modset_paths_raw(f, seen)?;
        let state: FxHashSet<&str> = self.c.state.iter().map(|s| s.name.as_str()).collect();
        Some(raw.into_iter().filter(|(n, _)| state.contains(n.as_str())).collect())
    }

    /// Names (and top-level struct fields) a function may write (state variables and its own
    /// storage parameters), with storage pointers resolved; None = anything.
    fn modset_paths_raw(
        &self,
        f: &'p Func<'a>,
        seen: &mut FxHashSet<String>,
    ) -> Option<FieldModset> {
        if f.is_static() {
            // A view or pure function writes no state, but each call out it makes bumps this
            // frame's STATICCALL counter (solc rejects CALL, DELEGATECALL and CALLCODE there), so
            // a summary of the call, and the havoc of a loop or caller that makes it, forget it.
            let owner = self.prog.contract(&f.contract).unwrap_or(self.c);
            let mut out = FieldModset::new();
            if self.calls_out(owner, f.item, &mut FxHashSet::default()) {
                merge_field(&mut out, "__staticcalls".to_string(), None);
                merge_field(&mut out, "__selector_calls".to_string(), None);
            }
            // Its `@custom:ghost` updates, and those of the functions it calls, still write
            // ghosts, which a summary of the call must forget as well.
            let key = format!("{}.{}/{}", f.contract, f.name, f.params.len());
            if seen.insert(key) {
                let mut w = FieldModset::new();
                // calls out write no state of ours from a view: only the ghosts above count
                let mut all = false;
                for s in self.fn_stmts(f) {
                    walk::all_stmts(s, &mut |s| {
                        walk::stmt_exprs(s, &mut |e| {
                            walk::sub_exprs(e, &mut |x| {
                                self.effects(x, owner, &mut w, &mut all, seen)
                            })
                        });
                        for g in self.stmt_specs(s, "ghost") {
                            walk::sub_exprs(g.expr, &mut |x| {
                                self.effects(x, owner, &mut w, &mut all, seen)
                            });
                        }
                        if let StmtKind::Block(bl) | StmtKind::UncheckedBlock(bl) = &s.kind {
                            for (tag, g) in self.prog.block_tail.get(&bl.span).into_iter().flatten()
                            {
                                if tag == "ghost" {
                                    walk::sub_exprs(g.expr, &mut |x| {
                                        self.effects(x, owner, &mut w, &mut all, seen)
                                    });
                                }
                            }
                        }
                    });
                }
                if let Some(b) = &f.item.body {
                    for (tag, g) in self.prog.block_tail.get(&b.span).into_iter().flatten() {
                        if tag == "ghost" {
                            walk::sub_exprs(g.expr, &mut |x| {
                                self.effects(x, owner, &mut w, &mut all, seen)
                            });
                        }
                    }
                }
                let ghost = |n: &String| {
                    [self.c, self.host]
                        .iter()
                        .any(|c| c.state.iter().any(|s| s.ghost && s.name == *n))
                };
                for (n, flds) in w {
                    if ghost(&n) {
                        match flds {
                            None => merge_field(&mut out, n, None),
                            Some(fs) => {
                                for fld in fs {
                                    merge_field(&mut out, n.clone(), Some(fld));
                                }
                            }
                        }
                    }
                }
            }
            return Some(out);
        }
        let key = format!("{}.{}/{}", f.contract, f.name, f.params.len());
        if !seen.insert(key) {
            return Some(FieldModset::new());
        }
        if f.item.body.is_none() || f.trusted {
            return None;
        }
        let mut out = FieldModset::new();
        let mut all = false;
        let mut stmts: Vec<&'a Stmt<'a>> = vec![];
        if let Some(b) = &f.item.body {
            stmts.extend(b.stmts.iter());
        }
        for m in f.item.header.modifiers.iter() {
            if let Some(md) = self.c.modifiers.get(m.name.last().as_str())
                && let Some(b) = &md.body
            {
                stmts.extend(b.stmts.iter());
            }
        }
        let owner = self.prog.contract(&f.contract).unwrap_or(self.c);
        let quiet = self.quiet_initcode_locals(owner, &stmts);
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| self.effects(x, owner, &mut out, &mut all, seen))
                });
                // `@custom:ghost x = e` updates write x
                for g in self.stmt_specs(s, "ghost") {
                    walk::sub_exprs(g.expr, &mut |x| {
                        self.effects(x, owner, &mut out, &mut all, seen)
                    });
                }
                if let StmtKind::Block(bl) | StmtKind::UncheckedBlock(bl) = &s.kind {
                    for (tag, g) in self.prog.block_tail.get(&bl.span).into_iter().flatten() {
                        if tag == "ghost" {
                            walk::sub_exprs(g.expr, &mut |x| {
                                self.effects(x, owner, &mut out, &mut all, seen)
                            });
                        }
                    }
                }
                if let StmtKind::Assembly(a) = &s.kind {
                    let mut asm_out = BTreeSet::new();
                    yul::asm_effects(
                        &a.block,
                        &mut asm_out,
                        &mut all,
                        self.lock_modset.get(),
                        &quiet,
                    );
                    if asm_out.contains("__raw") {
                        asm_out.extend(self.slot_taken.iter().cloned());
                    }
                    for n in asm_out {
                        merge_field(&mut out, n, None);
                    }
                }
            });
        }
        if let Some(b) = &f.item.body {
            for (tag, g) in self.prog.block_tail.get(&b.span).into_iter().flatten() {
                if tag == "ghost" {
                    walk::sub_exprs(g.expr, &mut |x| {
                        self.effects(x, owner, &mut out, &mut all, seen)
                    });
                }
            }
        }
        if all {
            return None;
        }
        let sret: Vec<String> = f
            .item
            .header
            .returns()
            .iter()
            .zip(&f.rets)
            .filter(|(p, _)| p.data_location == Some(ast::DataLocation::Storage))
            .map(|(_, (n, _))| n.clone())
            .collect();
        let al = self.alias_paths(&stmts, &sret, owner);
        let out = Self::expand_paths(out, &al);
        if out.contains_key("*") {
            return None;
        }
        Some(out)
    }

    // ---------------------------------------------------------------- lvalues
    fn assign(&mut self, l: &'a Expr<'a>, v: Val) -> R<()> {
        match &l.peel_parens().kind {
            ExprKind::Ident(id) if self.aliases.contains_key(id.as_str()) => {
                self.with_alias(id.as_str(), |s, t| s.assign(t, v))
            }
            ExprKind::Ident(id) => {
                let n = id.as_str();
                let key = if self.in_library()
                    && !self.env.contains_key(n)
                    && self.host.state.iter().any(|s| s.slot.is_some() && s.name == n)
                {
                    format!("@host.{n}")
                } else {
                    n.to_string()
                };
                let ty = self
                    .env
                    .get(&key)
                    .map(|x| x.ty.clone())
                    .ok_or((l.span, format!("assignment to unknown `{n}`")))?;
                self.check_stored_struct(l, &v, l.span)?;
                self.bind(&key, ty, v);
                Ok(())
            }
            ExprKind::Index(base, IndexKind::Index(Some(idx))) => {
                let b = self.eval(base)?;
                let mut i = self.eval(idx)?;
                if b.ty == Ty::Opaque {
                    // memory bytes written in place: another name may share them, and their
                    // contents (not tracked) become unknown
                    self.creation_code.clear();
                    self.quiet_initcode.clear();
                    self.abi_selectors.clear();
                    let t = self.decl("bytes", &Ty::Opaque);
                    return self.assign(base, Self::val(Ty::Opaque, t));
                }
                if let Ty::Map(k, _) = &b.ty {
                    i = Self::coerce(k, i);
                }
                if let Ty::Arr(..) = &b.ty {
                    let len = match &b.len {
                        Some(l) => l.clone(),
                        None => self.arr_len(&b.ty),
                    };
                    self.panic_unless(
                        &format!("(< {} {len})", i.t),
                        "array index may be out of bounds",
                        idx.span,
                    );
                }
                self.check_stored_struct(l, &v, l.span)?;
                let nb = Var {
                    ty: b.ty.clone(),
                    t: format!("(store {} {} {})", b.t, i.t, v.t),
                    len: b.len.clone(),
                };
                self.assign(base, nb)
            }
            ExprKind::Member(base, m) if m.name == sym::length => {
                let mut b = self.eval(base)?;
                b.len = Some(v.t);
                self.assign(base, b)
            }
            ExprKind::Member(base, m) => {
                let b = self.eval(base)?;
                let Ty::Struct(sn) = &b.ty else {
                    return Err((l.span, "unsupported assignment target".into()));
                };
                let fields = self
                    .prog
                    .struct_fields(sn)
                    .ok_or((l.span, format!("unknown struct `{sn}`")))?
                    .clone();
                if !fields.iter().any(|(f, _)| f == m.as_str()) {
                    return Err((l.span, format!("struct `{sn}` has no field `{m}`")));
                }
                let mut args: Vec<String> = fields
                    .iter()
                    .map(|(f, _)| {
                        if f == m.as_str() { v.t.clone() } else { format!("(|{sn}.{f}| {})", b.t) }
                    })
                    .collect();
                for f in dyn_fields(&fields) {
                    let len = if f == m.as_str() {
                        match &v.len {
                            Some(l) => l.clone(),
                            None => self.decl("len", &Ty::Uint(256)),
                        }
                    } else {
                        format!("(|{sn}.{f}.length| {})", b.t)
                    };
                    args.push(len);
                }
                let nb = Var {
                    ty: b.ty.clone(),
                    t: format!("(|mk.{sn}| {})", args.join(" ")),
                    len: None,
                };
                self.assign(base, nb)
            }
            ExprKind::Call(..) => {
                self.ret_alias = None;
                self.eval_multi(l)?;
                let Some((t, cap, owner)) = self.ret_alias.take() else {
                    return Err((l.span, "unsupported assignment target".into()));
                };
                self.with_env(cap, |vc| {
                    let saved_c = owner.map(|o| std::mem::replace(&mut vc.c, o));
                    let r = vc.assign(t, v);
                    if let Some(c) = saved_c {
                        vc.c = c;
                    }
                    r
                })
            }
            ExprKind::Tuple(_) => {
                Err((l.span, "tuple assignment must use a tuple right-hand side".into()))
            }
            _ => Err((l.span, "unsupported assignment target".into())),
        }
    }

    // ---------------------------------------------------------------- expressions
    pub(crate) fn eval_spec(&mut self, e: &'a Expr<'a>) -> R<Val> {
        let s = self.spec;
        self.spec = true;
        let r = self.eval(e);
        self.spec = s;
        r
    }

    fn eval_multi(&mut self, e: &'a Expr<'a>) -> R<Vec<Val>> {
        match &e.peel_parens().kind {
            ExprKind::Tuple(xs) if xs.len() != 1 => {
                let mut out = vec![];
                for x in xs.iter() {
                    match x.as_ref().unspan() {
                        Some(x) => out.push(self.eval(x)?),
                        None => out.push(Var { ty: Ty::Opaque, t: "0".into(), len: None }),
                    }
                }
                Ok(out)
            }
            ExprKind::Call(callee, args) => self.call(e, callee, args),
            ExprKind::Ternary(c, a, b)
                if !self.spec
                    && [a, b].iter().any(|x| match &x.peel_parens().kind {
                        ExprKind::Tuple(xs) => xs.len() != 1,
                        ExprKind::Call(..) => true,
                        _ => false,
                    }) =>
            {
                // the branches run on forked states, merged as an if statement's are: a call in
                // one branch must not leave its effects on the paths through the other
                let cv = self.eval(c)?;
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                self.assume(&cv.t);
                let av = self.eval_multi(a)?;
                let s1 = (
                    std::mem::replace(&mut self.guard, g0),
                    std::mem::replace(&mut self.env, env0),
                );
                self.assume(&format!("(not {})", cv.t));
                let bv = self.eval_multi(b)?;
                let s2 = (self.guard.clone(), self.env.clone());
                let (g, en) = self.merge(vec![s1, s2]);
                self.guard = g;
                self.env = en;
                if av.len() != bv.len() {
                    return Err((e.span, "tuple sizes differ".into()));
                }
                Ok(av
                    .into_iter()
                    .zip(bv)
                    .map(|(x, y)| Var {
                        ty: if x.ty == Ty::Lit { y.ty.clone() } else { x.ty.clone() },
                        t: format!("(ite {} {} {})", cv.t, x.t, y.t),
                        len: match (x.len, y.len) {
                            (Some(l1), Some(l2)) => Some(format!("(ite {} {l1} {l2})", cv.t)),
                            _ => None,
                        },
                    })
                    .collect())
            }
            ExprKind::Assign(l, None, r) if matches!(l.peel_parens().kind, ExprKind::Tuple(_)) => {
                if let ExprKind::Tuple(ls) = &l.peel_parens().kind {
                    for x in ls.iter().filter_map(|x| x.as_ref().unspan()) {
                        if matches!(&x.peel_parens().kind, ExprKind::Ident(i) if self.slocals.contains_key(i.as_str()))
                        {
                            return Err((
                                e.span,
                                "storage pointers set from a tuple are not supported".into(),
                            ));
                        }
                    }
                }
                let vals = self.eval_multi(r)?;
                if let ExprKind::Tuple(ls) = &l.peel_parens().kind {
                    for (l, v) in ls.iter().zip(vals.clone()) {
                        if let Some(l) = l.as_ref().unspan() {
                            self.assign(l, v)?;
                        }
                    }
                }
                Ok(vals)
            }
            _ => Ok(vec![self.eval(e)?]),
        }
    }

    /// A constant of contract `c` (or a file-level one), evaluated in a clean scope: its
    /// initializer can only name other constants.
    fn eval_const(&mut self, c: &'p Contract<'a>, n: &str, span: Span) -> Option<R<Val>> {
        let sv = c.state.iter().find(|s| s.name == n && s.constant)?;
        let Some(init) = sv.init else {
            return Some(Err((span, "constant without initializer".to_string())));
        };
        if self.depth > 16 {
            return Some(Err((span, "constants nested too deeply".to_string())));
        }
        let saved_env = std::mem::take(&mut self.env);
        let saved_aliases = std::mem::take(&mut self.aliases);
        let saved_slocals = std::mem::take(&mut self.slocals);
        let saved_alias_env = std::mem::take(&mut self.alias_env);
        let saved_alias_owner = std::mem::take(&mut self.alias_owner);
        let saved_c = std::mem::replace(&mut self.c, c);
        let saved_bound = std::mem::take(&mut self.bound);
        let saved_spec = std::mem::replace(&mut self.spec, false);
        self.depth += 1;
        let v = self.eval(init);
        self.depth -= 1;
        self.spec = saved_spec;
        self.bound = saved_bound;
        self.c = saved_c;
        self.aliases = saved_aliases;
        self.slocals = saved_slocals;
        self.alias_env = saved_alias_env;
        self.alias_owner = saved_alias_owner;
        self.env = saved_env;
        let ty = sv.ty.clone();
        Some(v.map(|v| Var { ty, ..v }))
    }

    /// The bytes of a constant bytes expression: a string or hex literal, or a constant
    /// initialized with one (`P`, `L.P`, a file-level constant).
    fn const_bytes(&self, e: &'a Expr<'a>, depth: usize) -> Option<Vec<u8>> {
        self.const_bytes_in(self.c, e, depth)
    }

    fn const_bytes_in(
        &self,
        owner: &Contract<'a>,
        e: &'a Expr<'a>,
        depth: usize,
    ) -> Option<Vec<u8>> {
        if depth > 8 {
            return None;
        }
        let lookup = |c: &Contract<'a>, n: &str| {
            c.state.iter().find(|s| s.constant && s.name == n).and_then(|s| s.init)
        };
        let init = match &e.peel_parens().kind {
            ExprKind::Lit(l, _) => {
                return match &l.kind {
                    LitKind::Str(_, b, _) => Some(b.as_byte_str().to_vec()),
                    _ => None,
                };
            }
            ExprKind::Ident(i) if !self.env.contains_key(i.as_str()) => {
                let n = i.as_str();
                lookup(owner, n).or_else(|| self.prog.contract(FREE).and_then(|c| lookup(c, n)))?
            }
            ExprKind::Member(b, m) => match &b.peel_parens().kind {
                ExprKind::Ident(c) if !self.env.contains_key(c.as_str()) => {
                    lookup(self.prog.contract(c.as_str())?, m.as_str())?
                }
                _ => return None,
            },
            _ => return None,
        };
        self.const_bytes_in(owner, init, depth + 1)
    }

    /// The memory bytes locals of these statements that hold quiet initcode
    /// (`bytes memory p = abi.encodePacked(P, ..)`, `P` passing `quiet_initcode`) and are
    /// never assigned again: an assembly `create` of `p` runs no outside code.
    fn quiet_initcode_locals(
        &self,
        owner: &Contract<'a>,
        stmts: &[&'a Stmt<'a>],
    ) -> FxHashSet<String> {
        let mut quiet = FxHashSet::default();
        let mut assigned: FxHashMap<String, usize> = FxHashMap::default();
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && let Some(n) = v.name
                    && let Some(i) = v.initializer.as_deref()
                    && let ExprKind::Call(callee, args) = &i.peel_parens().kind
                    && let ExprKind::Member(b, m) = &callee.peel_parens().kind
                    && matches!(&b.peel_parens().kind, ExprKind::Ident(a) if a.as_str() == "abi")
                    && m.as_str() == "encodePacked"
                    && args
                        .exprs()
                        .next()
                        .and_then(|a| self.const_bytes_in(owner, a, 0))
                        .is_some_and(|p| quiet_initcode(&p))
                {
                    quiet.insert(n.as_str().to_string());
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Assign(l, _, _) | ExprKind::Delete(l) => {
                            for r in walk::root(l) {
                                *assigned.entry(r).or_default() += 1;
                            }
                        }
                        _ => {}
                    })
                });
                if let StmtKind::Assembly(a) = &s.kind {
                    let mut w = BTreeSet::new();
                    let mut all = false;
                    yul::asm_effects(&a.block, &mut w, &mut all, false, &FxHashSet::default());
                    for r in w {
                        *assigned.entry(r).or_default() += 1;
                    }
                }
            });
        }
        quiet.retain(|n| !assigned.contains_key(n));
        quiet
    }

    /// A contract (or library, interface) named `n`.
    fn contract_named(&self, n: &str) -> Option<&'p Contract<'a>> {
        self.prog.contracts.iter().find(|c| c.name == n)
    }

    /// An opaque compile-time constant (a selector, an interface id): equal names, equal values.
    fn named_const(&mut self, name: &str, ty: &Ty) -> Val {
        let f = format!("|{name}|");
        self.declare_fun(&f, 0, "Int");
        if let Some(r) = ty.range(&f)
            && self.declared_funs.insert(format!("{f}/range"))
        {
            self.smt.send(&format!(
                "(assert {r})
"
            ));
        }
        Self::val(ty.clone(), f)
    }

    fn mk_struct(
        &mut self,
        n: &str,
        fields: &[(String, Ty)],
        args: &'a ast::CallArgs<'a>,
        span: Span,
    ) -> R<Val> {
        let mut vals = vec![];
        match &args.kind {
            ast::CallArgsKind::Named(named) => {
                for (f, _) in fields {
                    let a = named
                        .iter()
                        .find(|na| na.name.as_str() == f)
                        .ok_or((span, format!("missing field `{f}`")))?;
                    vals.push(self.eval(a.value)?);
                }
            }
            ast::CallArgsKind::Unnamed(_) => {
                for a in args.exprs() {
                    vals.push(self.eval(a)?);
                }
            }
        }
        if vals.len() != fields.len() {
            return Err((span, format!("struct `{n}` needs {} fields", fields.len())));
        }
        if vals.is_empty() {
            return Ok(Self::val(Ty::Struct(n.into()), format!("|S.{n}.zero|")));
        }
        let mut ts: Vec<String> = vals.iter().map(|v| v.t.clone()).collect();
        for ((_, t), v) in fields.iter().zip(&vals) {
            if matches!(t, Ty::Arr(_, None)) {
                let len = match &v.len {
                    Some(l) => l.clone(),
                    None => self.decl("len", &Ty::Uint(256)),
                };
                ts.push(len);
            }
        }
        let v = Self::val(Ty::Struct(n.into()), format!("(|mk.{n}| {})", ts.join(" ")));
        if !self.spec
            && let Some(i) = self.struct_inv(n, &v.t)?
        {
            self.prove(
                &i,
                &format!("invariant of struct `{n}` not established at construction"),
                span,
                None,
            );
        }
        Ok(v)
    }

    /// Evaluate through the storage pointer `name`: its target expression, with the values it
    /// captured (indices of a pointer a function returned) in scope.
    fn with_alias<T>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Self, &'a Expr<'a>) -> R<T>,
    ) -> R<T> {
        let t = self.aliases[name];
        let owner = self.alias_owner.get(name).copied();
        let saved_c = owner.map(|o| std::mem::replace(&mut self.c, o));
        let Some(cap) = self.alias_env.get(name).cloned() else {
            let r = f(self, t);
            if let Some(c) = saved_c {
                self.c = c;
            }
            return r;
        };
        let mut saved = vec![];
        for (k, v) in cap {
            saved.push((
                k.clone(),
                self.env.insert(k.clone(), v),
                self.aliases.remove(&k),
                self.alias_env.remove(&k),
                self.alias_owner.remove(&k),
            ));
        }
        let r = f(self, t);
        if let Some(c) = saved_c {
            self.c = c;
        }
        for (k, v, a, ae, ao) in saved {
            match v {
                Some(v) => self.env.insert(k.clone(), v),
                None => self.env.remove(&k),
            };
            if let Some(a) = a {
                self.aliases.insert(k.clone(), a);
            }
            if let Some(ae) = ae {
                self.alias_env.insert(k.clone(), ae);
            }
            if let Some(ao) = ao {
                self.alias_owner.insert(k, ao);
            }
        }
        r
    }

    fn val(ty: Ty, t: impl Into<String>) -> Val {
        Var { ty, t: t.into(), len: None }
    }

    fn eval(&mut self, e: &'a Expr<'a>) -> R<Val> {
        match &e.kind {
            ExprKind::Lit(lit, sub) => self.lit(lit, *sub, e.span),
            ExprKind::Ident(id)
                if self.aliases.contains_key(id.as_str())
                    && !self.bound.iter().any(|b| b == id.as_str()) =>
            {
                self.with_alias(id.as_str(), |s, t| s.eval(t))
            }
            ExprKind::Ident(id) => {
                let n = id.as_str();
                self.check_raw_enum(n, e.span)?;
                if let Some(v) = self.env.get(n) {
                    let v = v.clone();
                    if matches!(v.ty, Ty::Struct(_)) && self.c.state.iter().any(|s| s.name == n) {
                        self.assume_stored_struct(e, &v, e.span)?;
                    }
                    return Ok(v);
                }
                if self.spec && n == "result" {
                    if let [r] = &self.rets[..]
                        && let Some(v) = self.env.get(r)
                    {
                        return Ok(v.clone());
                    }
                    return Err((e.span, "`result` needs exactly one return value (name multiple returns or use `result0`, `result1`, ...)".into()));
                }
                if self.spec
                    && let Some(idx) =
                        n.strip_prefix("result").and_then(|s| s.parse::<usize>().ok())
                    && let Some(r) = self.rets.get(idx)
                    && let Some(v) = self.env.get(r)
                {
                    return Ok(v.clone());
                }
                let c = self.c;
                if let Some(v) = self.eval_const(c, n, e.span) {
                    return v;
                }
                if let Some(v) = self.fn_ref(None, n, e.span)? {
                    return Ok(v);
                }
                // A fixed-slot (ERC-7201 / StorageSlot) state variable belongs to the host
                // contract and is reached from library helpers via `@host.<name>`.
                if self.in_library()
                    && self.host.state.iter().any(|s| s.slot.is_some() && s.name == n)
                    && let Some(v) = self.env.get(&format!("@host.{n}"))
                {
                    let v = v.clone();
                    if matches!(v.ty, Ty::Struct(_)) {
                        self.assume_stored_struct(e, &v, e.span)?;
                    }
                    return Ok(v);
                }
                // a spec of a library function inlined into a contract (a loop invariant of
                // the library's loop) may name the host contract's state
                if self.spec
                    && let Some(v) = self.env.get(&format!("@host.{n}"))
                {
                    return Ok(v.clone());
                }
                Err((e.span, format!("unknown identifier `{n}`")))
            }
            ExprKind::Tuple(xs) => match &xs[..] {
                [x] if x.as_ref().unspan().is_some() => self.eval(x.as_ref().unspan().unwrap()),
                _ => Err((e.span, "tuples are only supported in assignments and returns".into())),
            },
            ExprKind::Unary(op, x) => self.unary(e, op.kind, x),
            ExprKind::Binary(l, op, r) => self.binary(e, op.kind, l, r),
            ExprKind::Assign(l, None, r) if matches!(&l.peel_parens().kind, ExprKind::Ident(i) if self.slocals.contains_key(i.as_str())) =>
            {
                let ExprKind::Ident(i) = &l.peel_parens().kind else { unreachable!() };
                let name = i.as_str().to_string();
                let cap;
                let owner;
                let target: &'a Expr<'a> = match &r.peel_parens().kind {
                    ExprKind::Ident(j) if self.aliases.contains_key(j.as_str()) => {
                        cap = self.alias_env.get(j.as_str()).cloned();
                        owner = self.alias_owner.get(j.as_str()).copied();
                        self.aliases[j.as_str()]
                    }
                    ExprKind::Ident(_) | ExprKind::Index(..) | ExprKind::Member(..) => {
                        cap = self.index_capture(r)?;
                        owner = None;
                        r
                    }
                    ExprKind::Call(..) => {
                        // a function returning a storage pointer we can follow
                        self.ret_alias = None;
                        self.eval_multi(r)?;
                        match self.ret_alias.take() {
                            Some((t, env, o)) => {
                                cap = Some(env);
                                owner = o;
                                t
                            }
                            None => {
                                return Err((
                                    e.span,
                                    format!(
                                        "storage pointer `{name}` set from a call whose result we cannot follow"
                                    ),
                                ));
                            }
                        }
                    }
                    _ => {
                        return Err((
                            e.span,
                            format!(
                                "storage pointer `{name}` set from a function call or conditional is not supported"
                            ),
                        ));
                    }
                };
                if let Some(old) = self.aliases.get(&name)
                    && !std::ptr::eq(*old, target)
                {
                    return Err((
                        e.span,
                        format!("storage pointer `{name}` is pointed at more than one location"),
                    ));
                }
                self.env.remove(&name);
                self.aliases.insert(name.clone(), target);
                match cap {
                    Some(c) => self.alias_env.insert(name.clone(), c),
                    None => self.alias_env.remove(&name),
                };
                match owner {
                    Some(o) => self.alias_owner.insert(name.clone(), o),
                    None => self.alias_owner.remove(&name),
                };
                self.with_alias(&name, |s, t| s.eval(t))
            }
            ExprKind::Assign(l, op, r) => {
                if matches!(l.peel_parens().kind, ExprKind::Tuple(_)) {
                    self.eval_multi(e)?;
                    return Ok(Self::val(Ty::Bool, "true"));
                }
                let v = match op {
                    None => self.eval(r)?,
                    Some(op) => {
                        let lv = self.eval(l)?;
                        let rv = self.eval(r)?;
                        self.arith(op.kind, lv, rv, e.span)?
                    }
                };
                self.assign(l, v.clone())?;
                Ok(v)
            }
            ExprKind::Ternary(c, a, b) => {
                let cv = self.eval(c)?;
                if self.spec {
                    let av = self.under_spec_cond(cv.t.clone(), |s| s.eval(a))?;
                    let bv = self.under_spec_cond(format!("(not {})", cv.t), |s| s.eval(b))?;
                    let len = match (&av.len, &bv.len) {
                        (Some(al), Some(bl)) => Some(format!("(ite {} {al} {bl})", cv.t)),
                        _ => None,
                    };
                    return Ok(Var {
                        ty: av.ty.clone(),
                        t: format!("(ite {} {} {})", cv.t, av.t, bv.t),
                        len,
                    });
                }
                // forked states, merged as an if statement's are (see the tuple form above)
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                self.assume(&cv.t);
                let av = self.eval(a)?;
                let s1 = (
                    std::mem::replace(&mut self.guard, g0),
                    std::mem::replace(&mut self.env, env0),
                );
                self.assume(&format!("(not {})", cv.t));
                let bv = self.eval(b)?;
                let s2 = (self.guard.clone(), self.env.clone());
                let (g, en) = self.merge(vec![s1, s2]);
                self.guard = g;
                self.env = en;
                let ty = Self::common_ty(&av.ty, &bv.ty);
                let len = match (&av.len, &bv.len) {
                    (Some(al), Some(bl)) => Some(format!("(ite {} {al} {bl})", cv.t)),
                    _ => None,
                };
                Ok(Var { ty, t: format!("(ite {} {} {})", cv.t, av.t, bv.t), len })
            }
            ExprKind::Index(base, IndexKind::Index(Some(idx))) => {
                let b = self.eval(base)?;
                let i = self.eval(idx)?;
                match &b.ty {
                    Ty::Map(k, v) => {
                        let i = Self::coerce(k, i);
                        let t = format!("(select {} {})", b.t, i.t);
                        let ty = (**v).clone();
                        if self.bound.is_empty()
                            && let Some(r) = ty.range(&t)
                        {
                            self.read_range(&r);
                        }
                        let out = Self::val(ty, t);
                        self.assume_stored_struct(e, &out, e.span)?;
                        Ok(out)
                    }
                    Ty::Arr(el, _) => {
                        let len = match &b.len {
                            Some(l) => l.clone(),
                            None => self.arr_len(&b.ty),
                        };
                        self.panic_unless(
                            &format!("(and (<= 0 {}) (< {} {len}))", i.t, i.t),
                            "array index may be out of bounds",
                            idx.span,
                        );
                        let t = format!("(select {} {})", b.t, i.t);
                        let ty = (**el).clone();
                        if self.bound.is_empty()
                            && let Some(r) = ty.range(&t)
                        {
                            self.read_range(&r);
                        }
                        let out = Self::val(ty, t);
                        self.assume_stored_struct(e, &out, e.span)?;
                        Ok(out)
                    }
                    Ty::Opaque => {
                        // A byte of bytes we do not track; an index past the length reverts.
                        let len = self.opaque_len(&b.t);
                        self.panic_unless(
                            &format!("(and (<= 0 {}) (< {} {len}))", i.t, i.t),
                            "bytes index may be out of bounds",
                            idx.span,
                        );
                        let t = self.decl("byte", &Ty::Uint(8));
                        Ok(Self::val(Ty::Uint(8), t))
                    }
                    Ty::Bytes(n) => {
                        // Byte i of a `bytesN`, counted from the first (highest) byte.
                        let k = (*n / 8) as u32;
                        self.panic_unless(
                            &format!("(and (<= 0 {}) (< {} {k}))", i.t, i.t),
                            "fixed bytes index may be out of bounds",
                            idx.span,
                        );
                        self.ensure_pow2();
                        let t =
                            format!("(mod (div {} (|pow2| (* 8 (- {} {})))) 256)", b.t, k - 1, i.t);
                        Ok(Self::val(Ty::Bytes(8), t))
                    }
                    t => Err((e.span, format!("cannot index a value of type {}", t.name()))),
                }
            }
            ExprKind::Member(base, m) => self.member(e, base, m.as_str()),
            ExprKind::Index(base, IndexKind::Range(lo, hi)) => {
                // A calldata/bytes slice reverts unless start <= end <= length. A spec only names
                // the value: it assumes nothing about the bounds, and the slice is unspecified
                // where they do not hold.
                let b = self.eval(base)?;
                let len = match (&b.len, &b.ty) {
                    (Some(l), _) => l.clone(),
                    (None, Ty::Opaque) => self.opaque_len(&b.t),
                    (None, ty) => self.arr_len(ty),
                };
                let lo = match lo {
                    Some(x) => self.eval(x)?.t,
                    None => "0".into(),
                };
                let hi = match hi {
                    Some(x) => self.eval(x)?.t,
                    None => len.clone(),
                };
                let ok = format!("(and (<= 0 {lo}) (<= {lo} {hi}) (<= {hi} {len}))");
                if !self.spec {
                    self.reverts_if(&format!("(not {ok})"));
                    self.assume(&ok);
                }
                let t = if b.ty == Ty::Opaque {
                    self.bytes_slice(&b.t, &lo, &hi, &ok)
                } else {
                    // a slice of an array of another element type: its contents are not tracked
                    self.decl("slice", &Ty::Opaque)
                };
                Ok(Self::val(Ty::Opaque, t))
            }
            ExprKind::Call(callee, args) => {
                let vs = self.call(e, callee, args)?;
                Ok(vs.into_iter().next().unwrap_or(Self::val(Ty::Bool, "true")))
            }
            ExprKind::Payable(args) => {
                let a = args
                    .exprs()
                    .next()
                    .ok_or((e.span, "payable() needs an argument".to_string()))?;
                let v = self.eval(a)?;
                Ok(Self::val(Ty::Addr, v.t))
            }
            ExprKind::Delete(x) => {
                let v = self.eval(x)?;
                let z = self.zero_var(&v.ty);
                self.assign(x, z)?;
                Ok(Self::val(Ty::Bool, "true"))
            }
            ExprKind::Array(xs) => {
                // an inline array literal: a fresh memory T[n], T the elements' common type (a
                // literal's smallest type), as solc types it
                let mut vals = vec![];
                for x in xs.iter() {
                    vals.push(self.eval(x)?);
                }
                let mobile = |v: &Val| -> Ty {
                    if v.ty != Ty::Lit {
                        return v.ty.clone();
                    }
                    let k: Option<BigInt> = v.t.parse().ok().or_else(|| {
                        v.t.strip_prefix("(- ")?
                            .strip_suffix(')')?
                            .parse::<BigInt>()
                            .ok()
                            .map(|k| -k)
                    });
                    match k {
                        Some(k) if k < BigInt::from(0) => {
                            let bits = (-k - 1u32).bits() + 1;
                            Ty::Int((bits.div_ceil(8) * 8).max(8) as u16)
                        }
                        Some(k) => Ty::Uint((k.bits().div_ceil(8) * 8).max(8) as u16),
                        None => Ty::Uint(256),
                    }
                };
                let Some(first) = vals.first() else {
                    return Err((e.span, "empty array literal".into()));
                };
                let el = vals.iter().fold(mobile(first), |t, v| Self::common_ty(&t, &mobile(v)));
                let n = vals.len();
                let ty = Ty::Arr(Box::new(el.clone()), Some(n as u64));
                let mut t = ty.zero();
                for (i, v) in vals.into_iter().enumerate() {
                    let v = Self::coerce(&el, v);
                    t = format!("(store {t} {i} {})", v.t);
                }
                Ok(Var { ty, t, len: Some(n.to_string()) })
            }
            _ => Err((e.span, "unsupported expression".into())),
        }
    }

    fn lit(&mut self, lit: &ast::Lit<'_>, sub: Option<ast::SubDenomination>, span: Span) -> R<Val> {
        let _ = sub; // Solar already folds sub-denominations into the literal value
        let mul = BigInt::from(1);
        match &lit.kind {
            LitKind::Number(n) => {
                let b: BigInt = n.to_string().parse().unwrap();
                Ok(Self::val(Ty::Lit, num(&(b * mul))))
            }
            LitKind::Bool(b) => Ok(Self::val(Ty::Bool, if *b { "true" } else { "false" })),
            LitKind::Address(a) => {
                let s = a.to_string();
                let b = BigInt::parse_bytes(s.trim_start_matches("0x").as_bytes(), 16)
                    .unwrap_or_default();
                Ok(Self::val(Ty::Addr, num(&b)))
            }
            LitKind::Str(_, b, _) => {
                // one term per literal content, so every evaluation (code and specs) agrees
                let bytes = b.as_byte_str();
                let hex: String = bytes.iter().map(|x| format!("{x:02x}")).collect();
                let t = format!("|str.0x{hex}|");
                if self.declared_funs.insert(t.clone()) {
                    self.declare_fun("sv_blen", 1, "Int");
                    self.smt.send(&format!(
                        "(declare-const {t} Int)
(assert (= (sv_blen {t}) {}))
",
                        bytes.len()
                    ));
                }
                Ok(Self::val(Ty::Opaque, t))
            }
            _ => Err((span, "unsupported literal".into())),
        }
    }

    fn unary(&mut self, e: &'a Expr<'a>, op: UnOpKind, x: &'a Expr<'a>) -> R<Val> {
        let v = self.eval(x)?;
        match op {
            UnOpKind::Not => Ok(Self::val(Ty::Bool, format!("(not {})", v.t))),
            UnOpKind::Neg => {
                // Unchecked `-x` wraps only at the type's minimum, where it is the minimum
                // again: an `ite` on that one value, rather than a `mod` over the type's
                // range, lets path facts that bound x settle it.
                if self.unchecked
                    && !self.spec
                    && let Ty::Int(_) = v.ty
                    && let Some((lo, _)) = v.ty.bounds()
                {
                    let t = match self.iv(&v.t) {
                        Some((l, _)) if l > lo => format!("(- {})", v.t),
                        _ => format!("(ite (= {} {}) {} (- {}))", v.t, num(&lo), num(&lo), v.t),
                    };
                    return Ok(Self::val(v.ty, t));
                }
                let r = Self::val(v.ty.clone(), format!("(- {})", v.t));
                self.fit(r, e.span)
            }
            UnOpKind::BitNot => match v.ty {
                Ty::Uint(n) | Ty::Bytes(n) => Ok(Self::val(
                    v.ty.clone(),
                    format!("(- {} {})", num(&(pow2(n as u32) - 1)), v.t),
                )),
                _ => Ok(Self::val(v.ty.clone(), format!("(- (- {}) 1)", v.t))),
            },
            UnOpKind::PreInc | UnOpKind::PostInc | UnOpKind::PreDec | UnOpKind::PostDec => {
                let k = if matches!(op, UnOpKind::PreInc | UnOpKind::PostInc) {
                    BinOpKind::Add
                } else {
                    BinOpKind::Sub
                };
                let nv = self.arith(k, v.clone(), Self::val(Ty::Lit, "1"), e.span)?;
                self.assign(x, nv.clone())?;
                Ok(if op.is_prefix() { nv } else { v })
            }
        }
    }

    fn binary(
        &mut self,
        e: &'a Expr<'a>,
        op: BinOpKind,
        l: &'a Expr<'a>,
        r: &'a Expr<'a>,
    ) -> R<Val> {
        use BinOpKind::*;
        match op {
            And | Or => {
                let lv = self.eval(l)?;
                if self.spec {
                    let lt = if op == And { lv.t.clone() } else { format!("(not {})", lv.t) };
                    let rv = self.under_spec_cond(lt, |s| s.eval(r))?;
                    let o = if op == And { "and" } else { "or" };
                    return Ok(Self::val(Ty::Bool, format!("({o} {} {})", lv.t, rv.t)));
                }
                // The right operand runs only where the left one leaves the result open: on a
                // forked state, merged with the one that skips it as an if statement's are (see
                // the ternary), so that what it does (a call the counters record, the havoc of
                // a call that may reenter, a write) stays off the paths the left one decides.
                // An operand without effects leaves both states equal, and the guard as it was
                // when only the guard was merged.
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                let lt = if op == And { lv.t.clone() } else { format!("(not {})", lv.t) };
                self.assume(&lt);
                let rv = self.eval(r)?;
                let ran = (self.guard.clone(), self.env.clone());
                let skipped = if g0 == "false" { g0 } else { format!("(and {g0} (not {lt}))") };
                let (g, en) = self.merge(vec![(skipped, env0), ran]);
                self.guard = g;
                self.env = en;
                let o = if op == And { "and" } else { "or" };
                Ok(Self::val(Ty::Bool, format!("({o} {} {})", lv.t, rv.t)))
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                let (a, b) = Self::widen_pair(a, b);
                let t = match op {
                    Eq => format!("(= {} {})", a.t, b.t),
                    Ne => format!("(not (= {} {}))", a.t, b.t),
                    Lt => format!("(< {} {})", a.t, b.t),
                    Le => format!("(<= {} {})", a.t, b.t),
                    Gt => format!("(> {} {})", a.t, b.t),
                    _ => format!("(>= {} {})", a.t, b.t),
                };
                Ok(Self::val(Ty::Bool, t))
            }
            _ => {
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                self.arith(op, a, b, e.span)
            }
        }
    }

    /// Range handling for an arithmetic result: math in specs, wrap in `unchecked`, panic
    /// otherwise.
    fn fit(&mut self, v: Val, span: Span) -> R<Val> {
        if self.spec || v.ty == Ty::Lit {
            return Ok(v);
        }
        let Some((lo, hi)) = v.ty.bounds() else {
            return Ok(v);
        };
        if self.unchecked {
            return Ok(Self::val(v.ty.clone(), self.wrapr(&v.ty, &v.t, &lo, &hi)));
        }
        if let Some((l, h)) = self.iv(&v.t)
            && l >= lo
            && h <= hi
        {
            // in range by construction: no overflow obligation, no solver query
            self.checks += 1;
            let guard = self.guard.clone();
            let range = format!("(and (<= {} {}) (<= {} {}))", num(&lo), v.t, v.t, num(&hi));
            self.smt.settled(&guard, &range, Role::Side, "the interval analysis bounds it");
            return Ok(v);
        }
        let t = self.def("arith", "Int", &v.t);
        self.panic_unless(
            &format!("(and (<= {} {t}) (<= {t} {}))", num(&lo), num(&hi)),
            "possible arithmetic overflow/underflow",
            span,
        );
        Ok(Self::val(v.ty, t))
    }

    fn arith(&mut self, op: BinOpKind, a: Val, b: Val, span: Span) -> R<Val> {
        use BinOpKind::*;
        let (a, b) =
            if matches!(op, BitAnd | BitOr | BitXor) { Self::widen_pair(a, b) } else { (a, b) };
        let ty = if matches!(op, Pow | Shl | Shr | Sar) {
            // The result has the base's type. A literal base with a non-literal exponent or shift
            // amount is computed as uint256 (int256 if negative) since Solidity 0.7.
            match (&a.ty, &b.ty) {
                (Ty::Lit, Ty::Lit) => Ty::Lit,
                (Ty::Lit, _) if a.t.starts_with("(-") => Ty::Int(256),
                (Ty::Lit, _) => Ty::Uint(256),
                _ => a.ty.clone(),
            }
        } else {
            Self::common_ty(&a.ty, &b.ty)
        };
        // the type code would compute in, which a spec's << still wraps at
        let code_ty = if ty == Ty::Lit { Ty::Uint(256) } else { ty.clone() };
        let ty = if self.spec { Ty::Lit } else { ty };
        // exponent / shift amount small enough for the pow2 table even in (unbounded) spec math
        let small = |scale: u64| {
            b.ty.bounds()
                .is_some_and(|(lo, hi)| lo >= BigInt::from(0) && hi * scale < BigInt::from(256))
        };
        let signed = matches!(ty, Ty::Int(_));
        let (x, y) = (a.t, b.t.clone());
        let t = match op {
            Add => format!("(+ {x} {y})"),
            Sub => format!("(- {x} {y})"),
            // multiplying by a 0/1 flag (bool-to-int idioms) is a choice, not nonlinear arithmetic
            Mul if y.starts_with("(ite ") && y.ends_with(" 1 0)") => {
                format!("(ite {} {x} 0)", &y[5..y.len() - 5])
            }
            Mul if x.starts_with("(ite ") && x.ends_with(" 1 0)") => {
                format!("(ite {} {y} 0)", &x[5..x.len() - 5])
            }
            Mul => format!("(* {x} {y})"),
            Div | Rem => {
                self.panic_unless(&format!("(not (= {y} 0))"), "possible division by zero", span);
                let q = if signed || self.spec {
                    format!(
                        "(* (ite (< {y} 0) (- 1) 1) (ite (>= {x} 0) (div {x} (abs {y})) (- (div (- {x}) (abs {y})))))"
                    )
                } else {
                    format!("(div {x} {y})")
                };
                if op == Div { q } else { format!("(- {x} (* {y} {q}))") }
            }
            Pow => {
                let lit: Option<u32> = y.parse().ok();
                match (x.parse::<BigInt>().ok(), lit) {
                    (Some(bx), Some(k)) => num(&bx.pow(k)),
                    (_, Some(k)) if k <= 8 => {
                        if k == 0 {
                            "1".into()
                        } else {
                            format!("(* {})", vec![x.as_str(); k as usize].join(" "))
                        }
                    }
                    (Some(bx), None)
                        if bx > BigInt::from(1)
                            && (&bx & (&bx - 1u32)) == BigInt::from(0)
                            && (!self.spec || small(bx.bits() - 1)) =>
                    {
                        // (2^j)^y = 2^(j*y); exact through the pow2 table (see ensure_pow2)
                        let j = bx.bits() - 1;
                        self.ensure_pow2();
                        format!("(|pow2| (* {j} {y}))")
                    }
                    (Some(bx), None)
                        if bx > BigInt::from(1) && (&bx & (&bx - 1u32)) == BigInt::from(0) =>
                    {
                        // spec math is unbounded: 2^e is exact through the table for 0 <= e < 256,
                        // and for larger e an uninterpreted value known to be at least 2^256 (so a
                        // 256-bit word divided by it is 0, as the EVM's shift gives)
                        let j = bx.bits() - 1;
                        self.ensure_pow2();
                        if self.declared_funs.insert("sv_pow2big/1".into()) {
                            self.smt.send(&format!(
                                "(declare-fun sv_pow2big (Int) Int)\n(assert (forall ((e Int)) (! (>= (sv_pow2big e) {}) :pattern ((sv_pow2big e)))))\n",
                                num(&pow2(256))
                            ));
                        }
                        self.declare_fun("sv_pow", 2, "Int");
                        let e = format!("(* {j} {y})");
                        format!(
                            "(ite (and (<= 0 {e}) (< {e} 256)) (|pow2| {e}) (ite (< {e} 0) (sv_pow {x} {y}) (sv_pow2big {e})))"
                        )
                    }
                    (Some(bx), None) if bx == BigInt::from(10u32) => {
                        // 10^e is exact through the pow10 table for 0 <= e < 78, and for larger e
                        // an uninterpreted value known to be at least 2^256 (so checked uint256
                        // reverts iff e >= 78, and unchecked wraps without assuming 0 mod 2^256).
                        self.ensure_pow10();
                        if self.declared_funs.insert("sv_pow10big/1".into()) {
                            self.smt.send(&format!(
                                "(declare-fun sv_pow10big (Int) Int)\n(assert (forall ((e Int)) (! (>= (sv_pow10big e) {}) :pattern ((sv_pow10big e)))))\n",
                                num(&pow2(256))
                            ));
                        }
                        self.declare_fun("sv_pow", 2, "Int");
                        format!(
                            "(ite (and (<= 0 {y}) (< {y} 78)) (|pow10| {y}) (ite (< {y} 0) (sv_pow {x} {y}) (sv_pow10big {y})))"
                        )
                    }
                    _ => {
                        self.declare_fun("sv_pow", 2, "Int");
                        format!("(sv_pow {x} {y})")
                    }
                }
            }
            Shl | Shr | Sar => {
                let k: Option<u32> = y.parse().ok();
                match k {
                    Some(k) => {
                        let p = num(&pow2(k));
                        if op == Shl {
                            let (lo, hi) =
                                code_ty.bounds().unwrap_or((BigInt::from(0), pow2(256) - 1));
                            return Ok(Self::val(
                                ty,
                                self.wrapr(&code_ty, &format!("(* {x} {p})"), &lo, &hi),
                            ));
                        }
                        return Ok(Self::val(ty, format!("(div {x} {p})")));
                    }
                    // exact: x << y = x * 2^y wrapped as code wraps it (at the operand's width,
                    // 256 bits for a spec's integer), x >> y = floor(x / 2^y); 2^y for y >= 256
                    // reads 2^256, which gives 0 (or -1 for negative x) as the EVM does
                    None => {
                        self.ensure_pow2();
                        let p = format!("(|pow2| {y})");
                        if op == Shl {
                            let (lo, hi) =
                                code_ty.bounds().unwrap_or((BigInt::from(0), pow2(256) - 1));
                            return Ok(Self::val(
                                ty,
                                self.wrapr(&code_ty, &format!("(* {x} {p})"), &lo, &hi),
                            ));
                        }
                        return Ok(Self::val(ty, format!("(div {x} {p})")));
                    }
                }
            }
            BitAnd | BitOr | BitXor => {
                let n = match ty {
                    Ty::Uint(n) | Ty::Bytes(n) => n,
                    Ty::Lit => 256,
                    _ => {
                        let f = format!("sv_bit{op:?}").to_lowercase();
                        self.declare_fun(&f, 2, "Int");
                        return Ok(Self::val(ty, format!("({f} {x} {y})")));
                    }
                };
                let bv = match op {
                    BitAnd => "bvand",
                    BitOr => "bvor",
                    _ => "bvxor",
                };
                let (bx, by) = (self.bv_term(&x, n as u32), self.bv_term(&y, n as u32));
                return Ok(Self::val(ty, format!("(bv2nat ({bv} {bx} {by}))")));
            }
            _ => return Err((span, format!("unsupported operator {op:?}"))),
        };
        self.fit(Self::val(ty, t), span)
    }

    fn abi_ty_from_ty(&self, ty: &Ty) -> Option<String> {
        Some(match ty {
            Ty::Bool => "bool".into(),
            Ty::Uint(n) => format!("uint{n}"),
            Ty::Int(n) => format!("int{n}"),
            Ty::Addr | Ty::Contract(_) => "address".into(),
            Ty::Bytes(n) => format!("bytes{}", n / 8),
            Ty::Enum(..) => "uint8".into(),
            Ty::Arr(el, sz) => {
                let inner = self.abi_ty_from_ty(el)?;
                match sz {
                    Some(n) => format!("{inner}[{n}]"),
                    None => format!("{inner}[]"),
                }
            }
            Ty::Struct(sn) => {
                if let Some((owner, st)) = self.prog.struct_items.get(sn.as_str()) {
                    let scope = owner.as_deref().and_then(|o| self.prog.contract(o));
                    let mut parts = Vec::with_capacity(st.fields.len());
                    for field in st.fields.iter() {
                        parts.push(self.abi_ty(scope, &field.ty)?);
                    }
                    return Some(format!("({})", parts.join(",")));
                }
                let fields = self.prog.struct_fields(sn)?;
                let mut parts = Vec::with_capacity(fields.len());
                for (_, fty) in fields {
                    parts.push(self.abi_ty_from_ty(fty)?);
                }
                format!("({})", parts.join(","))
            }
            Ty::Opaque | Ty::Lit | Ty::Map(..) | Ty::Fn(_) => return None,
        })
    }

    fn abi_ty(&self, scope: Option<&Contract<'a>>, t: &'a ast::Type<'a>) -> Option<String> {
        match &t.kind {
            ast::TypeKind::Elementary(e) => Some(match e {
                ast::ElementaryType::Bool => "bool".into(),
                ast::ElementaryType::Address(_) => "address".into(),
                ast::ElementaryType::UInt(n) => format!("uint{}", n.bits()),
                ast::ElementaryType::Int(n) => format!("int{}", n.bits()),
                ast::ElementaryType::FixedBytes(n) => format!("bytes{}", n.bytes()),
                ast::ElementaryType::Bytes => "bytes".into(),
                ast::ElementaryType::String => "string".into(),
            }),
            ast::TypeKind::Array(a) => {
                let inner = self.abi_ty(scope, &a.element)?;
                match ty_of(self.prog, scope, t) {
                    Ty::Arr(_, Some(n)) => Some(format!("{inner}[{n}]")),
                    Ty::Arr(_, None) => Some(format!("{inner}[]")),
                    _ => None,
                }
            }
            ast::TypeKind::Custom(p) => {
                let name = p.last().as_str();
                let qual = if p.segments().len() >= 2 {
                    Some(p.segments()[p.segments().len() - 2].as_str())
                } else {
                    None
                };
                if let Some((canon, uty)) = self.prog.resolve_udvt(scope, qual, name) {
                    if self.prog.udvt_bytes.contains(canon)
                        && let Ty::Uint(n) | Ty::Bytes(n) = uty
                    {
                        return Some(format!("bytes{}", n / 8));
                    }
                    return self.abi_ty_from_ty(uty);
                }
                let ty = ty_of(self.prog, scope, t);
                self.abi_ty_from_ty(&ty)
            }
            _ => None,
        }
    }

    fn func_abi_selector(&self, owner: &'p Contract<'a>, f: &'p Func<'a>) -> Option<u32> {
        let scope = self.prog.contract(&f.contract).or(Some(owner));
        let mut parts = Vec::with_capacity(f.item.header.parameters.len());
        for p in f.item.header.parameters.iter() {
            parts.push(self.abi_ty(scope, &p.ty)?);
        }
        let sig = format!("{}({})", f.name, parts.join(","));
        let h = alloy_primitives::keccak256(sig.as_bytes());
        Some(u32::from_be_bytes([h[0], h[1], h[2], h[3]]))
    }

    fn fn_selector(&self, owner: &'p Contract<'a>, name: &str) -> Option<u32> {
        let matches: Vec<&Func<'a>> = owner
            .funcs
            .iter()
            .filter(|f| f.name == name && f.is_entry() && !f.item.kind.is_constructor())
            .collect();
        let [f] = matches[..] else { return None };
        self.func_abi_selector(owner, f)
    }

    fn resolve_fn_ref<'b>(
        &'b self,
        e: &'a Expr<'a>,
    ) -> Option<(Option<&'p Contract<'a>>, &'b str, &'a str)> {
        match &e.peel_parens().kind {
            ExprKind::Member(b2, f) => match &b2.peel_parens().kind {
                ExprKind::Ident(c) => {
                    let owner = if c.as_str() == "this" {
                        Some(self.c)
                    } else {
                        self.contract_named(c.as_str()).or_else(|| {
                            self.env.get(c.as_str()).and_then(|v| match &v.ty {
                                Ty::Contract(cn) => self.contract_named(cn),
                                _ => None,
                            })
                        })
                    };
                    Some((owner, c.as_str(), f.as_str()))
                }
                _ => None,
            },
            ExprKind::Ident(f) => Some((Some(self.c), self.c.name.as_str(), f.as_str())),
            _ => None,
        }
    }

    fn expr_fn_selector(&self, e: &'a Expr<'a>) -> Option<u32> {
        let (owner, _, fname) = self.resolve_fn_ref(e)?;
        owner.and_then(|o| self.fn_selector(o, fname))
    }

    fn lookup_abi_selector(&self, term: &str) -> Option<String> {
        let mut cur = term;
        for _ in 0..8 {
            if let Some(sel) = self.abi_selectors.get(cur) {
                return Some(sel.clone());
            }
            match self.defs.get(cur) {
                Some(d) => cur = d.as_str(),
                None => break,
            }
        }
        None
    }

    fn interface_id(&self, owner: &'p Contract<'a>) -> Option<u32> {
        if !owner.kind.is_interface() {
            return None;
        }
        let mut id = 0u32;
        for f in owner.funcs.iter().filter(|f| {
            f.contract == owner.name
                && f.is_entry()
                && matches!(f.item.kind, ast::FunctionKind::Function)
        }) {
            id ^= self.func_abi_selector(owner, f)?;
        }
        Some(id)
    }

    fn member(&mut self, e: &'a Expr<'a>, base: &'a Expr<'a>, m: &str) -> R<Val> {
        if m == "selector" {
            // Compute the 4-byte keccak256 ABI selector when the target function signature is
            // known unambiguously; otherwise fall back to an opaque constant per named member.
            if let Some((owner, cname, fname)) = self.resolve_fn_ref(base) {
                if let Some(sel) = owner.and_then(|o| self.fn_selector(o, fname)) {
                    return Ok(Self::val(Ty::Bytes(32), sel.to_string()));
                }
                return Ok(self.named_const(&format!("sel.{cname}.{fname}"), &Ty::Bytes(32)));
            }
        }
        if let ExprKind::Member(b2, en) = &base.kind {
            // `C.Enum.Variant`
            if let ExprKind::Ident(cn) = &b2.kind
                && self.contract_named(cn.as_str()).is_some()
                && let Some((canon, _)) =
                    self.prog.resolve_enum(Some(self.c), Some(cn.as_str()), en.as_str())
                && let Some(idx) = enum_index(self.prog, canon, m)
            {
                return Ok(Self::val(Ty::Lit, idx.to_string()));
            }
        }
        if let ExprKind::Ident(b) = &base.kind {
            let key = format!("{}.{m}", b.as_str());
            if let Some(v) = self.env.get(&key) {
                return Ok(v.clone());
            }
            if !self.env.contains_key(b.as_str())
                && let Some(owner) = self.contract_named(b.as_str())
            {
                // `Lib.CONSTANT` / `C.CONSTANT`
                if let Some(v) = self.eval_const(owner, m, e.span) {
                    return v;
                }
                // `Lib.f` as a value
                if owner.kind == ast::ContractKind::Library
                    && let Some(v) = self.fn_ref(Some(owner), m, e.span)?
                {
                    return Ok(v);
                }
            }
            if let Some((canon, _)) = self.prog.resolve_enum(Some(self.c), None, b.as_str()) {
                // enum member: find index
                let idx = enum_index(self.prog, canon, m).unwrap_or(0);
                return Ok(Self::val(Ty::Lit, idx.to_string()));
            }
        }
        if let ExprKind::TypeCall(t) = &base.kind {
            if m == "interfaceId" {
                let n = match &t.kind {
                    ast::TypeKind::Custom(p) => p.last().as_str().to_string(),
                    _ => "?".into(),
                };
                if let Some(id) = self.contract_named(&n).and_then(|o| self.interface_id(o)) {
                    return Ok(Self::val(Ty::Bytes(32), id.to_string()));
                }
                return Ok(self.named_const(&format!("iid.{n}"), &Ty::Bytes(32)));
            }
            if m == "name" || m == "creationCode" || m == "runtimeCode" {
                let v = self.decl("typeinfo", &Ty::Opaque);
                if m == "creationCode"
                    && let ast::TypeKind::Custom(p) = &t.kind
                {
                    self.creation_code.insert(v.clone(), p.last().as_str().to_string());
                }
                return Ok(Self::val(Ty::Opaque, v));
            }
            let ty = self.ty_of_decl(t);
            let (lo, hi) = ty.bounds().ok_or((e.span, "type(..) of non-integer".to_string()))?;
            return Ok(Self::val(ty, num(if m == "max" { &hi } else { &lo })));
        }
        if !["length", "balance", "code", "codehash"].contains(&m) {
            let b = self.eval(base)?;
            if let Ty::Struct(sn) = &b.ty {
                let fty = self
                    .prog
                    .struct_fields(sn)
                    .and_then(|fs| fs.iter().find(|(f, _)| f == m))
                    .map(|(_, t)| t.clone())
                    .ok_or((e.span, format!("struct `{sn}` has no field `{m}`")))?;
                let t = format!("(|{sn}.{m}| {})", b.t);
                if self.bound.is_empty()
                    && let Some(r) = fty.range(&t)
                {
                    self.read_range(&r);
                }
                let len = match fty {
                    Ty::Arr(_, Some(n)) => Some(n.to_string()),
                    // the struct value's own length of its dynamic array field: read twice
                    // (in code and in a spec) from one value, it is the same
                    Ty::Arr(_, None) => {
                        let l = format!("(|{sn}.{m}.length| {})", b.t);
                        if self.bound.is_empty() {
                            self.smt.send(&format!(
                                "(assert {})
",
                                Ty::Uint(256).range(&l).unwrap()
                            ));
                        }
                        Some(l)
                    }
                    _ => None,
                };
                return Ok(Var { len, ty: fty, t });
            }
            return Err((e.span, format!("unsupported member access `.{m}` on {}", b.ty.name())));
        }
        if m == "length" {
            let b = self.eval(base)?;
            return match b.len {
                Some(l) => Ok(Self::val(Ty::Uint(256), l)),
                None if b.ty.fixed_len().is_some() => {
                    Ok(Self::val(Ty::Uint(256), b.ty.fixed_len().unwrap().to_string()))
                }
                None if b.ty == Ty::Opaque => {
                    // untracked bytes: the length is a function of the value, so the same
                    // value read twice (in code and in a spec) has the same length
                    self.declare_fun("sv_blen", 1, "Int");
                    let t = format!("(sv_blen {})", b.t);
                    if self.bound.is_empty() {
                        self.smt.send(&format!(
                            "(assert {})
",
                            Ty::Uint(256).range(&t).unwrap()
                        ));
                    }
                    Ok(Self::val(Ty::Uint(256), t))
                }
                None => {
                    let t = self.decl("len", &Ty::Uint(256));
                    Ok(Self::val(Ty::Uint(256), t))
                }
            };
        }
        if m == "balance" {
            let b = self.eval(base)?;
            if let Some(bal) =
                self.env.get("__balance").or_else(|| self.env.get("@host.__balance")).cloned()
            {
                let t = format!("(select {} {})", bal.t, b.t);
                if self.bound.is_empty() {
                    self.smt.send(&format!(
                        "(assert {})
",
                        Ty::Uint(256).range(&t).unwrap()
                    ));
                }
                return Ok(Self::val(Ty::Uint(256), t));
            }
        }
        if (m == "code" || m == "codehash")
            && let Some(ep) =
                self.env.get("__code_epoch").or_else(|| self.env.get("@host.__code_epoch")).cloned()
        {
            // the code at an address is a function of the address and the code epoch
            let b = self.eval(base)?;
            let f = format!("sv_{m}");
            self.declare_fun(&f, 2, "Int");
            let t = format!("({f} {} {})", b.t, ep.t);
            if m == "code" {
                if self.declared_funs.insert(format!("sv_code_zero/{}", ep.t)) {
                    self.declare_fun("sv_blen", 1, "Int");
                    self.smt.send(&format!("(assert (= (sv_blen (sv_code 0 {})) 0))\n", ep.t));
                }
                return Ok(Self::val(Ty::Opaque, t));
            }
            if self.bound.is_empty() {
                self.smt.send(&format!("(assert {})\n", Ty::Uint(256).range(&t).unwrap()));
            }
            return Ok(Self::val(Ty::Uint(256), t));
        }
        if m == "balance" || m == "code" || m == "codehash" {
            let b = self.eval(base)?;
            let _ = b;
            let t = self.decl(m, &Ty::Uint(256));
            return Ok(Self::val(Ty::Uint(256), t));
        }
        Err((e.span, format!("unsupported member access `.{m}`")))
    }

    fn call(
        &mut self,
        e: &'a Expr<'a>,
        callee: &'a Expr<'a>,
        args: &'a ast::CallArgs<'a>,
    ) -> R<Vec<Val>> {
        let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
        let callee = match &callee.kind {
            ExprKind::CallOptions(c, opts) => {
                // every option is evaluated (it may revert); only the value is modelled
                let mut value = None;
                for o in opts.iter() {
                    let v = self.eval(o.value)?;
                    if o.name.name == sym::value {
                        value = Some(v.t);
                    }
                }
                self.call_value = value;
                &**c
            }
            _ => {
                self.call_value = None;
                callee
            }
        };
        match &callee.kind {
            ExprKind::Ident(id)
                if self.env.get(id.as_str()).is_some_and(|v| matches!(v.ty, Ty::Fn(_))) =>
            {
                let v = self.env[id.as_str()].clone();
                self.call_ptr(e, v, &argv)
            }
            ExprKind::Ident(id) => {
                let n = id.as_str();
                match n {
                    "require" => {
                        let c = self.eval(argv[0])?;
                        self.reverts_if(&format!("(not {})", c.t));
                        self.assume(&c.t);
                        return Ok(vec![]);
                    }
                    "assert" => {
                        let c = self.eval(argv[0])?;
                        self.prove(&c.t, "assertion failed", e.span, None);
                        return Ok(vec![]);
                    }
                    "revert" => {
                        self.reverts_if("true");
                        self.guard = "false".into();
                        return Ok(vec![]);
                    }
                    "old" if self.spec => {
                        let mut oldenv = self.old.clone().ok_or((
                            e.span,
                            "old() is only allowed in postconditions and loop invariants"
                                .to_string(),
                        ))?;
                        for b in &self.bound {
                            if let Some(v) = self.env.get(b) {
                                oldenv.insert(b.clone(), v.clone());
                            }
                        }
                        let saved = std::mem::replace(&mut self.env, oldenv);
                        let r = self.eval(argv[0]);
                        self.env = saved;
                        return Ok(vec![r?]);
                    }
                    "__implies" => {
                        let a = self.eval(argv[0])?;
                        let b = self.under_spec_cond(a.t.clone(), |s| s.eval(argv[1]))?;
                        return Ok(vec![Self::val(Ty::Bool, format!("(=> {} {})", a.t, b.t))]);
                    }
                    "keccak256" => return Ok(vec![self.keccak_solidity(&argv)?]),
                    "sha256" | "ripemd160" => {
                        let (kind, vals) = self.hash_args(&argv)?;
                        let t = self.hash_flat(n, &kind, &vals);
                        let ty = Ty::Uint(256);
                        if self.bound.is_empty() {
                            self.smt.send(&format!("(assert {})\n", ty.range(&t).unwrap()));
                        }
                        return Ok(vec![Self::val(ty, t)]);
                    }
                    "ecrecover" => {
                        let mut xs = vec![];
                        for a in &argv {
                            xs.push(self.eval(a)?.t);
                        }
                        self.declare_fun("sv_ecrecover", xs.len(), "Int");
                        self.ret_bound("sv_ecrecover", &Ty::Addr);
                        let t = format!("(sv_ecrecover {})", xs.join(" "));
                        if self.bound.is_empty() {
                            self.smt.send(&format!(
                                "(assert {})
",
                                Ty::Addr.range(&t).unwrap()
                            ));
                        }
                        return Ok(vec![Self::val(Ty::Addr, t)]);
                    }
                    "addmod" | "mulmod" => {
                        let a = self.eval(argv[0])?;
                        let b = self.eval(argv[1])?;
                        let m = self.eval(argv[2])?;
                        self.panic_unless(
                            &format!("(not (= {} 0))", m.t),
                            "possible division by zero",
                            e.span,
                        );
                        let o = if n == "addmod" { "+" } else { "*" };
                        return Ok(vec![Self::val(
                            Ty::Uint(256),
                            format!("(mod ({o} {} {}) {})", a.t, b.t, m.t),
                        )]);
                    }
                    "gasleft" | "blockhash" => {
                        let t = self.decl(n, &Ty::Uint(256));
                        return Ok(vec![Self::val(Ty::Uint(256), t)]);
                    }
                    _ => {}
                }
                if let Some(idx) = n.strip_prefix("__q").and_then(|i| i.parse::<usize>().ok()) {
                    return Ok(vec![self.quant(e, idx, argv[0])?]);
                }
                if let Some(sn) = self.prog.resolve_struct(Some(self.c), None, n)
                    && let Some(fields) = self.prog.struct_fields(sn).cloned()
                {
                    return Ok(vec![self.mk_struct(sn, &fields, args, e.span)?]);
                }
                if self.prog.contract(n).is_some() {
                    let v = self.eval(argv[0])?;
                    return Ok(vec![Self::val(Ty::Contract(n.into()), v.t)]);
                }
                if let Some((canon, k)) = self.prog.resolve_enum(Some(self.c), None, n) {
                    let v = self.eval(argv[0])?;
                    let ty = Ty::Enum(canon.into(), k);
                    self.panic_unless(
                        &ty.range(&v.t).unwrap(),
                        "enum conversion out of range",
                        e.span,
                    );
                    return Ok(vec![Self::val(ty, v.t)]);
                }
                let c = self.c;
                let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                if let Some(f) = pick(&c.funcs, n, &vals) {
                    let caps = self.storage_arg_caps(f, &argv, e.span)?;
                    let rets = self.internal_call(c, f, vals, e.span, false)?;
                    self.write_back_storage_params(f, &argv, &caps, e.span)?;
                    return Ok(rets);
                }
                // a file-level (free) function
                let free = self.prog.contract(FREE);
                let Some((lib, f)) = free.and_then(|l| Some((l, pick(&l.funcs, n, &vals)?))) else {
                    return Err((e.span, format!("unknown function `{n}`")));
                };
                let caps = self.storage_arg_caps(f, &argv, e.span)?;
                let rets = self.internal_call(lib, f, vals, e.span, true)?;
                self.write_back_storage_params(f, &argv, &caps, e.span)?;
                Ok(rets)
            }
            ExprKind::Type(t) => {
                let ty = self.ty_of_decl(t);
                let v = self.eval(argv[0])?;
                Ok(vec![self.cast(ty, v)])
            }
            ExprKind::New(t) => {
                let value = self.call_value.take();
                match &t.kind {
                    ast::TypeKind::Array(a) => {
                        // a fresh zeroed memory array of the given length
                        let el = self.ty_of_decl(&a.element);
                        let n = self.eval(argv[0])?;
                        self.alloc_limit(&n.t, 32);
                        let ty = Ty::Arr(Box::new(el), None);
                        Ok(vec![Var { t: ty.zero(), ty, len: Some(n.t) }])
                    }
                    ast::TypeKind::Elementary(_) => {
                        for a in &argv {
                            let n = self.eval(a)?;
                            self.alloc_limit(&n.t, 1);
                        }
                        let t = self.decl("newbytes", &Ty::Opaque);
                        Ok(vec![Self::val(Ty::Opaque, t)])
                    }
                    ast::TypeKind::Custom(p) => {
                        // contract creation: its constructor is outside code that may call back
                        // in, like any external call; the result is a fresh address
                        let cn = p.last().as_str().to_string();
                        for a in &argv {
                            self.eval(a)?;
                        }
                        // The creation fails, and `new` reverts, where the constructor reverts,
                        // the value exceeds this contract's balance, or (with a salt) the address
                        // already holds code. None of that is decided here: outside a `try` (or
                        // inside a `try` without a catch-all clause), the failure counts as
                        // possible.
                        let in_try = self.try_ctx.as_ref().is_some_and(|c| c.span == e.span);
                        if !in_try {
                            self.reverts_if("true");
                        } else {
                            let (catch_all, sel) = {
                                let ctx = self.try_ctx.as_mut().unwrap();
                                ctx.catch_state = Some((self.guard.clone(), self.env.clone()));
                                (ctx.catch_all, ctx.sel.clone())
                            };
                            if !catch_all {
                                self.reverts_if("true");
                            }
                            self.assume(&format!("(= {sel} 0)"));
                            if let Some(v) = value.as_deref()
                                && let Some(short) = self.unfunded(v)
                            {
                                self.assume(&format!("(not {short})"));
                            }
                        }
                        let value_sent = value.clone();
                        if let Some(v) = value {
                            self.send_value(&v, None);
                        }
                        let ty = if self.contract_named(&cn).is_some() {
                            Ty::Contract(cn.clone())
                        } else {
                            Ty::Addr
                        };
                        if self.deploys_quietly(&cn) {
                            // only C's own code runs, which cannot call back in; the address
                            // now holds new code
                            self.bump_code_epoch();
                            let r = self.fresh_var("created", &ty);
                            // past a failed creation only within a `try`, whose catch runs
                            self.assume(&format!("(not (= {} 0))", r.t));
                            self.created(&r.t, &cn);
                            if let Some(v) = value_sent {
                                self.record_value_sent(&r.t, &v, None);
                            }
                            return Ok(vec![r]);
                        }
                        let r = self.external_call(vec![ty], false, e.span)?;
                        self.assume(&format!("(not (= {} 0))", r[0].t));
                        if self.contract_named(&cn).is_some() {
                            self.created(&r[0].t, &cn);
                        }
                        if let Some(v) = value_sent {
                            self.record_value_sent(&r[0].t, &v, None);
                        }
                        Ok(r)
                    }
                    _ => Err((e.span, "unsupported `new`".into())),
                }
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                // Qualified UDVT wrap/unwrap (`Owner.Udvt.wrap(x)` / `Owner.Udvt.unwrap(x)`).
                if let ExprKind::Member(b2, un) = &base.peel_parens().kind
                    && let ExprKind::Ident(owner) = &b2.peel_parens().kind
                    && (m == "wrap" || m == "unwrap")
                    && let Some((_, uty)) =
                        self.prog.resolve_udvt(Some(self.c), Some(owner.as_str()), un.as_str())
                {
                    let uty = uty.clone();
                    let v = self.eval(argv[0])?;
                    return Ok(vec![Self::val(if m == "wrap" { uty } else { v.ty.clone() }, v.t)]);
                }
                if let ExprKind::Ident(b) = &base.kind {
                    let bn = b.as_str();
                    if bn == "super" {
                        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                        let f = self
                            .super_target(m, &vals, e.span)
                            .ok_or((e.span, format!("cannot resolve `super.{m}` here")))?;
                        let c = self.c;
                        let caps = self.storage_arg_caps(f, &argv, e.span)?;
                        let rets = self.internal_call(c, f, vals, e.span, false)?;
                        self.write_back_storage_params(f, &argv, &caps, e.span)?;
                        return Ok(rets);
                    }
                    if bn == "abi" {
                        // the encoded bytes of abi.decode, as a term
                        let mut decode_src: Option<String> = None;
                        // leading 4-byte selector of abi.encodeWithSelector/Signature/encodeCall
                        let mut encode_sel: Option<String> = None;
                        for (ai, a) in
                            argv.iter().enumerate().take(if m == "decode" { 1 } else { argv.len() })
                        {
                            // function references (encodeCall's target) and types are not values
                            let fref = (m == "encodeCall" && ai == 0)
                                || match &a.peel_parens().kind {
                                    ExprKind::Type(_) => true,
                                    ExprKind::Member(b, _) => {
                                        matches!(&b.kind, ExprKind::Ident(i) if self.contract_named(i.as_str()).is_some() && !self.env.contains_key(i.as_str()))
                                    }
                                    ExprKind::Ident(i) => {
                                        !self.env.contains_key(i.as_str())
                                            && self.c.funcs.iter().any(|f| f.name == i.as_str())
                                    }
                                    _ => false,
                                };
                            if m == "encodeCall" && ai == 0 {
                                if let Some(s) = self.expr_fn_selector(a) {
                                    encode_sel = Some(s.to_string());
                                }
                            } else if !fref {
                                if m == "decode" && ai == 0 {
                                    let v = self.eval(a)?;
                                    if v.ty.sort() == "Int" {
                                        decode_src = Some(v.t);
                                    }
                                } else if m == "encodeWithSelector" && ai == 0 {
                                    let v = self.eval(a)?;
                                    encode_sel = Some(self.cast(Ty::Bytes(32), v).t);
                                } else if m == "encodeWithSignature" && ai == 0 {
                                    if let Some(sig) = self.const_bytes(a, 0) {
                                        let h = alloy_primitives::keccak256(&sig);
                                        let s = u32::from_be_bytes([h[0], h[1], h[2], h[3]]);
                                        encode_sel = Some(s.to_string());
                                    }
                                    self.eval_multi(a)?;
                                } else {
                                    self.eval_multi(a)?;
                                }
                            }
                        }
                        if m == "decode" && argv.len() == 2 {
                            // Decoding reverts on data too short or not of the types' ranges,
                            // which the untracked bytes do not tell.
                            self.reverts_if("true");
                            // decoded values are arbitrary values of their types
                            let tys: Vec<&'a Expr<'a>> = match &argv[1].peel_parens().kind {
                                ExprKind::Tuple(xs) if xs.len() != 1 => xs
                                    .iter()
                                    .filter_map(|x| x.as_ref().unspan().map(|x| &**x))
                                    .collect(),
                                _ => vec![argv[1].peel_parens()],
                            };
                            let mut out = vec![];
                            let n_tys = tys.len();
                            for te in tys {
                                let ty = self.decode_ty(te)?;
                                if let Ty::Struct(sn) = &ty {
                                    let prefix = format!("S_{sn}.{}.{n_tys}", out.len());
                                    let t = self.decode_struct(sn, &prefix, decode_src.as_deref());
                                    out.push(Self::val(ty, t));
                                } else if let (
                                    Some(src),
                                    Ty::Bool
                                    | Ty::Uint(_)
                                    | Ty::Bytes(_)
                                    | Ty::Int(_)
                                    | Ty::Addr
                                    | Ty::Contract(_)
                                    | Ty::Enum(..)
                                    | Ty::Opaque,
                                ) = (&decode_src, &ty)
                                {
                                    // decoding is a function of the bytes (as keccak256 is): the
                                    // same bytes decode to the same value, within the type's range
                                    let mangled: String = format!("{ty:?}")
                                        .chars()
                                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                                        .collect();
                                    let f =
                                        format!("|sv_decode.{mangled}.{}.{}|", out.len(), n_tys);
                                    self.declare_fun(&f, 1, &ty.sort());
                                    let app = format!("({f} {src})");
                                    if let Some(r) = ty.range(&format!("({f} sv_b)"))
                                        && self.declared_funs.insert(format!("{f}/range"))
                                    {
                                        self.smt.send(&format!(
                                                "(assert (forall ((sv_b Int)) (! {r} :pattern (({f} sv_b)))))\n"
                                            ));
                                    }
                                    out.push(Self::val(ty.clone(), app));
                                } else {
                                    out.push(self.fresh_var("decoded", &ty));
                                }
                            }
                            return Ok(out);
                        }
                        let t = self.decl("abi", &Ty::Opaque);
                        if let Some(sel) = encode_sel {
                            self.abi_selectors.insert(t.clone(), sel);
                        }
                        if m == "encodePacked"
                            && argv
                                .first()
                                .and_then(|a| self.const_bytes(a, 0))
                                .is_some_and(|p| quiet_initcode(&p))
                        {
                            self.quiet_initcode.insert(t.clone());
                        }
                        return Ok(vec![Self::val(Ty::Opaque, t)]);
                    }
                    if let Some(sn) = self
                        .contract_named(bn)
                        .and_then(|_| self.prog.resolve_struct(Some(self.c), Some(bn), m))
                        && let Some(fields) = self.prog.struct_fields(sn).cloned()
                    {
                        return Ok(vec![self.mk_struct(sn, &fields, args, e.span)?]);
                    }
                    if let Some((canon, k)) = self.prog.resolve_enum(Some(self.c), Some(bn), m) {
                        let v = self.eval(argv[0])?;
                        let ty = Ty::Enum(canon.into(), k);
                        self.panic_unless(
                            &ty.range(&v.t).unwrap(),
                            "enum conversion out of range",
                            e.span,
                        );
                        return Ok(vec![Self::val(ty, v.t)]);
                    }
                    if let Some((_, uty)) = self.prog.resolve_udvt(Some(self.c), None, bn)
                        && (m == "wrap" || m == "unwrap")
                    {
                        let uty = uty.clone();
                        let v = self.eval(argv[0])?;
                        return Ok(vec![Self::val(
                            if m == "wrap" { uty } else { v.ty.clone() },
                            v.t,
                        )]);
                    }
                    if let Some(lib) =
                        self.prog.contract(bn).filter(|c| c.kind == ast::ContractKind::Library)
                    {
                        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                        let f = pick(&lib.funcs, m, &vals)
                            .ok_or((e.span, format!("unknown library function `{bn}.{m}`")))?;
                        let caps = self.storage_arg_caps(f, &argv, e.span)?;
                        let rets = self.internal_call(lib, f, vals, e.span, true)?;
                        self.write_back_storage_params(f, &argv, &caps, e.span)?;
                        return Ok(rets);
                    }
                    // Explicit base-contract call (`Base.fn(...)`).
                    if !self.env.contains_key(bn)
                        && self.prog.contract(bn).is_some_and(|c| {
                            matches!(
                                c.kind,
                                ast::ContractKind::Contract | ast::ContractKind::AbstractContract
                            )
                        })
                    {
                        let cands: Vec<&'p Func<'a>> = self
                            .c
                            .funcs
                            .iter()
                            .chain(self.c.overridden.iter())
                            .filter(|f| {
                                f.contract == bn && f.name == m && f.params.len() == argv.len()
                            })
                            .collect();
                        if !cands.is_empty() {
                            let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                            let f = pick_in(cands, &vals)
                                .ok_or((e.span, format!("cannot resolve `{bn}.{m}` here")))?;
                            let c = self.c;
                            let caps = self.storage_arg_caps(f, &argv, e.span)?;
                            let rets = self.internal_call(c, f, vals, e.span, false)?;
                            self.write_back_storage_params(f, &argv, &caps, e.span)?;
                            return Ok(rets);
                        }
                    }
                }
                if let Some((lib, f, vals, all)) = self.pick_using(base, m, &argv)? {
                    let caps = self.storage_arg_caps(f, &all, e.span)?;
                    let rets = self.internal_call(lib, f, vals, e.span, true)?;
                    self.write_back_storage_params(f, &all, &caps, e.span)?;
                    return Ok(rets);
                }
                if matches!(base.kind, ExprKind::Type(_)) && m == "concat" {
                    // bytes.concat / string.concat
                    for a in &argv {
                        self.eval(a)?;
                    }
                    let t = self.decl("concat", &Ty::Opaque);
                    return Ok(vec![Self::val(Ty::Opaque, t)]);
                }
                // the base may itself be a call (`I(t)`), which must not take this call's value
                let value = self.call_value.take();
                let bv = self.eval(base)?;
                self.call_value = value;
                match (&bv.ty, m) {
                    (Ty::Arr(el, _), "push") => {
                        let el = (**el).clone();
                        let len = match &bv.len {
                            Some(l) => l.clone(),
                            None => self.arr_len(&bv.ty),
                        };
                        let v = match argv.first() {
                            Some(a) => self.eval(a)?,
                            None => self.zero_var(&el),
                        };
                        self.check_stored_struct(base, &v, e.span)?;
                        let nlen =
                            self.fit(Self::val(Ty::Uint(256), format!("(+ {len} 1)")), e.span)?;
                        let nb = Var {
                            ty: bv.ty.clone(),
                            t: format!("(store {} {len} {})", bv.t, v.t),
                            len: Some(nlen.t),
                        };
                        self.assign(base, nb)?;
                        Ok(vec![])
                    }
                    (Ty::Arr(..), "pop") => {
                        let len = match &bv.len {
                            Some(l) => l.clone(),
                            None => self.arr_len(&bv.ty),
                        };
                        self.panic_unless(
                            &format!("(> {len} 0)"),
                            "pop() on a possibly empty array",
                            e.span,
                        );
                        let nb = Var {
                            ty: bv.ty.clone(),
                            t: bv.t.clone(),
                            len: Some(format!("(- {len} 1)")),
                        };
                        self.assign(base, nb)?;
                        Ok(vec![])
                    }
                    (_, "transfer" | "send")
                        if argv.len() == 1 && !matches!(bv.ty, Ty::Contract(_)) =>
                    {
                        let v = self.eval(argv[0])?;
                        let to = bv.t.clone();
                        if self.in_library() {
                            return self.with_host(|s| s.transfer_send(m, &to, v));
                        }
                        self.transfer_send(m, &to, v)
                    }
                    (_, "call" | "delegatecall" | "staticcall") => {
                        let value = self.call_value.take();
                        let mut sel = SelectorKind::Unknown;
                        for (ai, a) in argv.iter().enumerate() {
                            // `new bytes(n)` only allocates memory: nothing to evaluate
                            if let ExprKind::Call(c, nargs) = &a.kind
                                && matches!(c.kind, ExprKind::New(_))
                            {
                                if ai == 0
                                    && let Some(n) = nargs.exprs().next()
                                    && let ExprKind::Lit(l, _) = &n.peel_parens().kind
                                    && let LitKind::Number(k) = &l.kind
                                    && *k < alloy_primitives::U256::from(4u8)
                                {
                                    sel = SelectorKind::None;
                                }
                                continue;
                            }
                            let cbytes = if ai == 0 { self.const_bytes(a, 0) } else { None };
                            let v = self.eval(a)?;
                            if ai == 0 {
                                if let Some(bytes) = cbytes {
                                    sel = if bytes.len() < 4 {
                                        SelectorKind::None
                                    } else {
                                        let s = u32::from_be_bytes([
                                            bytes[0], bytes[1], bytes[2], bytes[3],
                                        ]);
                                        SelectorKind::Exact(s.to_string())
                                    };
                                } else if let Some(s) = self.lookup_abi_selector(&v.t) {
                                    sel = SelectorKind::Exact(s);
                                }
                            }
                        }
                        if self.spec {
                            return Ok(vec![
                                self.fresh_var("call_ok", &Ty::Bool),
                                self.fresh_var("ext_ret", &Ty::Opaque),
                            ]);
                        }
                        // A low-level call may fail (returning false, moving nothing); on success
                        // its value leaves this contract before the callee runs.
                        let ok = self.decl("call_ok", &Ty::Bool);
                        let counter = match m {
                            "delegatecall" => "__delegatecalls",
                            "staticcall" => "__staticcalls",
                            _ => "__calls",
                        };
                        self.count_call(counter, &bv.t, value.as_deref());
                        self.record_selector_call(&bv.t, sel);
                        if let Some(v) = value {
                            self.send_value(&v, Some(&ok));
                            self.record_value_sent(&bv.t, &v, Some(&ok));
                        }
                        let mut r = if m == "delegatecall" {
                            self.delegate_call(vec![Ty::Bool, Ty::Opaque], e.span)?
                        } else {
                            self.external_call(
                                vec![Ty::Bool, Ty::Opaque],
                                m == "staticcall",
                                e.span,
                            )?
                        };
                        r[0] = Self::val(Ty::Bool, ok);
                        Ok(r)
                    }
                    (Ty::Contract(cn), _) => {
                        let value = self.call_value.take();
                        let mut avals = vec![];
                        for a in &argv {
                            avals.push(self.eval(a)?);
                        }
                        let target = self.prog.contract(cn).and_then(|c| pick(&c.funcs, m, &avals));
                        let (rets, st) = match target {
                            Some(f) => {
                                (f.rets.iter().map(|(_, t)| t.clone()).collect(), f.is_static())
                            }
                            None => (vec![Ty::Opaque], false),
                        };
                        if self.spec {
                            // A spec-side call names the callee's return value in this state; the
                            // body did not execute it, so it must not record runtime effects,
                            // check/assume interface contracts, or assume `target != address(0)`.
                            let mut out: Vec<Val> =
                                rets.iter().map(|t| self.fresh_var("ext_ret", t)).collect();
                            if st && target.is_some() {
                                let tv = Var { ty: bv.ty.clone(), t: bv.t.clone(), len: None };
                                self.deterministic_view(cn, m, &tv, &avals, &mut out);
                            }
                            return Ok(out);
                        }
                        // a high-level call with value reverts unless the value is sent
                        let value_t = value.clone();
                        // An interface's exported contract (its functions' requires/ensures, over
                        // their parameters and returns): callers are checked against it, and its
                        // ensures are trusted of whatever code answers.
                        let iface = target.filter(|f| {
                            (!f.requires.is_empty() || !f.ensures.is_empty())
                                && self
                                    .prog
                                    .contract(cn)
                                    .is_some_and(|c| c.kind.is_interface() || f.item.body.is_none())
                        });
                        if let Some(f) = iface {
                            self.iface_requires(f, &avals, e.span)?;
                        }
                        let counter = if st { "__staticcalls" } else { "__calls" };
                        let call_sel = match (target, self.prog.contract(cn)) {
                            (Some(f), Some(owner)) => match self.func_abi_selector(owner, f) {
                                Some(s) => SelectorKind::Exact(s.to_string()),
                                None => SelectorKind::Unknown,
                            },
                            _ => SelectorKind::Unknown,
                        };
                        let in_try = self.try_ctx.as_ref().is_some_and(|c| c.span == e.span);
                        if in_try {
                            // High-level calls to a codeless target revert outside the `try` (solc
                            // checks `extcodesize(t) > 0` for void returns, and empty return data
                            // fails ABI decoding uncaught for non-void returns). Only assume
                            // `code.length > 0` for void returns, since precompiles have empty code
                            // yet may return data for non-void calls.
                            if let Some(clen) = self.code_len(&bv.t) {
                                self.reverts_if(&format!("(= {clen} 0)"));
                                if rets.is_empty() {
                                    self.assume(&format!("(> {clen} 0)"));
                                }
                            } else {
                                self.reverts_if("true");
                            }
                            self.assume(&format!("(not (= {} 0))", bv.t));
                            let catch_all = self.try_ctx.as_ref().unwrap().catch_all;
                            // Without a catch-all clause, an unfunded CALL fails with empty return
                            // data and reverts uncaught regardless of interface succeeds-if.
                            if !catch_all
                                && let Some(v) = value.as_deref()
                                && let Some(short) = self.unfunded(v)
                            {
                                self.reverts_if(&short);
                            }
                            // Without a catch-all clause, an arbitrary revert escapes; with return
                            // values, malformed/short return data also reverts uncaught on decode.
                            if !catch_all || !rets.is_empty() {
                                let live = match target.filter(|f| !f.succeeds.is_empty()) {
                                    Some(f) => Some(self.iface_succeeds(f, &avals)?),
                                    None => None,
                                };
                                match live {
                                    Some(p) => self.reverts_if(&format!("(not {p})")),
                                    None => self.reverts_if("true"),
                                }
                            }
                            // The CALL/STATICCALL itself executes before failing into catch, so
                            // both success and catch paths see the incremented call counters.
                            self.count_call(counter, &bv.t, value_t.as_deref());
                            self.record_selector_call(&bv.t, call_sel);
                            let sel = {
                                let ctx = self.try_ctx.as_mut().unwrap();
                                ctx.catch_state = Some((self.guard.clone(), self.env.clone()));
                                ctx.sel.clone()
                            };
                            self.assume(&format!("(= {sel} 0)"));
                            // An unfunded call fails before entering the callee, so it cannot
                            // take the success branch.
                            if let Some(v) = value.as_deref()
                                && let Some(short) = self.unfunded(v)
                            {
                                self.assume(&format!("(not {short})"));
                            }
                        } else {
                            // the CALL itself fails, before the callee runs (so whatever its
                            // interface promises), where the value exceeds this contract's balance
                            if let Some(v) = value.as_deref()
                                && let Some(short) = self.unfunded(v)
                            {
                                self.reverts_if(&short);
                            }
                            // Any external call may revert (the callee reverts, runs out of gas, or
                            // isn't a contract), unless its interface promises it returns under its
                            // succeeds-if.
                            let live = match target.filter(|f| !f.succeeds.is_empty()) {
                                Some(f) => Some(self.iface_succeeds(f, &avals)?),
                                None => None,
                            };
                            match live {
                                Some(p) => self.reverts_if(&format!("(not {p})")),
                                None => self.reverts_if("true"),
                            }
                            self.count_call(counter, &bv.t, value_t.as_deref());
                            self.record_selector_call(&bv.t, call_sel);
                        }
                        if let Some(v) = value {
                            self.send_value(&v, None);
                            self.record_value_sent(&bv.t, &v, None);
                        }
                        // a contract this VC created whose code here runs nothing outside
                        let quiet = !st && self.quiet_target(&bv.t, m, target);
                        let mut out = if quiet {
                            self.call_value = None;
                            rets.iter().map(|t| self.fresh_var("ext_ret", t)).collect()
                        } else {
                            self.external_call(rets, st, e.span)?
                        };
                        // A high-level call to an address without code reverts (the callee is
                        // checked for code, or its return data comes back short), and the zero
                        // address holds none: on return the target is not 0.
                        self.assume(&format!("(not (= {} 0))", bv.t));
                        if st && target.is_some() {
                            let tv = Var { ty: bv.ty.clone(), t: bv.t.clone(), len: None };
                            self.deterministic_view(cn, m, &tv, &avals, &mut out);
                        }
                        if let Some(f) = iface {
                            self.iface_ensures(f, &avals, &out, e.span)?;
                        }
                        Ok(out)
                    }
                    _ => Err((e.span, format!("unsupported call `.{m}(..)`"))),
                }
            }
            _ => {
                // a call through a function pointer some expression computes
                let v = self.eval(callee)?;
                if matches!(v.ty, Ty::Fn(_)) {
                    return self.call_ptr(e, v, &argv);
                }
                Err((e.span, "unsupported call".into()))
            }
        }
    }

    /// The internal function `n` names as a value (in library `lib`, or else in this contract
    /// or among the free functions): its tag, typed by its signature. None when `n` names no
    /// function; an error when it names several (an overload a value cannot pick here).
    fn fn_ref(&mut self, lib: Option<&'p Contract<'a>>, n: &str, span: Span) -> R<Option<Val>> {
        let fns = |c: &'p Contract<'a>| -> Vec<&'p Func<'a>> {
            c.funcs
                .iter()
                .filter(|f| f.name == n && !f.item.kind.is_modifier() && f.name != "constructor")
                .collect()
        };
        let mut found = None;
        let owners: Vec<&'p Contract<'a>> = match lib {
            Some(l) => vec![l],
            None => [Some(self.c), self.prog.contract(FREE)].into_iter().flatten().collect(),
        };
        for c in owners {
            let fs = fns(c);
            if fs.len() > 1 {
                return Err((span, format!("overloaded function `{n}` used as a value")));
            }
            if let Some(f) = fs.first() {
                found = Some((c, *f));
                break;
            }
        }
        let Some((c, f)) = found else { return Ok(None) };
        if self.spec {
            return Err((span, format!("function `{n}` used as a value in a spec")));
        }
        if f.item.header.visibility() == Some(ast::Visibility::External) {
            return Err((span, format!("external function `{n}` used as an internal value")));
        }
        let t = self.fn_tag(c, f);
        let sig = (
            f.params.iter().map(|p| p.1.clone()).collect(),
            f.rets.iter().map(|r| r.1.clone()).collect(),
        );
        Ok(Some(Self::val(Ty::Fn(Box::new(sig)), t)))
    }

    /// The tag of internal function `f` as a pointer value: a constant of its own, nonzero and
    /// distinct from every other function's tag. Tags are symbolic, so nothing a proof shows
    /// depends on how the compiled code numbers functions (code offsets, or ids).
    fn fn_tag(&mut self, c: &'p Contract<'a>, f: &'p Func<'a>) -> String {
        if let Some((_, _, t)) = self.fn_tags.iter().find(|(_, g, _)| std::ptr::eq(*g, f)) {
            return t.clone();
        }
        let t = format!("|fnptr.{}|", self.fn_tags.len() + 1);
        let mut decl = format!(
            "(declare-const {t} Int)
(assert (and (< 0 {t}) (< {t} {})))
",
            num(&pow2(256))
        );
        for (_, _, o) in &self.fn_tags {
            decl.push_str(&format!(
                "(assert (not (= {t} {o})))
"
            ));
        }
        self.smt.send(&decl);
        self.fn_tags.push((c, f, t.clone()));
        t
    }

    /// A call through internal function pointer `v`. The pointer holds 0 (unset: Solidity
    /// panics) or the tag of a function this VC referenced as a value, of the pointer's arity,
    /// which is an obligation: a value from anywhere else (arithmetic in assembly, storage)
    /// fails with a counterexample. Each target the path allows runs as an internal call; a
    /// target whose parameter or return types differ from the pointer's (a cast that
    /// reinterprets memory) is not modelled.
    fn call_ptr(&mut self, e: &'a Expr<'a>, v: Val, argv: &[&'a Expr<'a>]) -> R<Vec<Val>> {
        let Ty::Fn(sig) = v.ty.clone() else { unreachable!() };
        let (ptys, rtys) = *sig;
        if self.spec {
            return Err((e.span, "call through a function pointer in a spec".into()));
        }
        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
        let cands: Vec<(&'p Contract<'a>, &'p Func<'a>, String)> = self
            .fn_tags
            .iter()
            .filter(|(_, f, _)| f.params.len() == ptys.len() && f.rets.len() == rtys.len())
            .cloned()
            .collect();
        let mut member = vec![format!("(= {} 0)", v.t)];
        member.extend(cands.iter().map(|(_, _, t)| format!("(= {} {t})", v.t)));
        let member = format!("(or {})", member.join(" "));
        self.must_hold(
            &member,
            "call through a function pointer that may hold no internal function of its type (one from storage, or computed in assembly)",
            e.span,
        )?;
        self.panic_unless(
            &format!("(not (= {} 0))", v.t),
            "call through an unset function pointer",
            e.span,
        );
        let zeros = |s: &Self| rtys.iter().map(|t| s.zero_var(t)).collect::<Vec<_>>();
        if self.guard == "false" {
            return Ok(zeros(self));
        }
        let mut live = vec![];
        for (c, f, t) in cands {
            let guard = self.guard.clone();
            if matches!(self.smt.check(&guard, &format!("(not (= {} {t}))", v.t), &[]), Res::Unsat)
            {
                continue;
            }
            let same = |a: &Ty, b: &Ty| {
                a == b || matches!((a, b), (Ty::Addr | Ty::Contract(_), Ty::Addr | Ty::Contract(_)))
            };
            for (i, ((pn, pt), at)) in f.params.iter().zip(&ptys).enumerate() {
                if !same(pt, at) {
                    return Err((
                        e.span,
                        format!(
                            "call through a function pointer of type {} to `{}`, whose parameter {} (`{pn}`) is {}: casts that reinterpret a value are not modelled",
                            Ty::Fn(Box::new((ptys.clone(), rtys.clone()))).name(),
                            f.name,
                            i + 1,
                            pt.name()
                        ),
                    ));
                }
            }
            for (i, ((_, rt), want)) in f.rets.iter().zip(&rtys).enumerate() {
                if !same(rt, want) {
                    return Err((
                        e.span,
                        format!(
                            "call through a function pointer of type {} to `{}`, whose return value {} is {}: casts that reinterpret a value are not modelled",
                            Ty::Fn(Box::new((ptys.clone(), rtys.clone()))).name(),
                            f.name,
                            i + 1,
                            rt.name()
                        ),
                    ));
                }
            }
            live.push((c, f, t));
        }
        let retype = |rets: Vec<Val>| -> Vec<Val> {
            rets.into_iter().zip(&rtys).map(|(r, t)| Var { ty: t.clone(), ..r }).collect()
        };
        match live.len() {
            0 => {
                // every path here calls an unset pointer and panicked
                self.guard = "false".into();
                Ok(zeros(self))
            }
            1 => {
                let (c, f, _) = live.pop().unwrap();
                let lib = c.kind == ast::ContractKind::Library;
                let caps = self.storage_arg_caps(f, argv, e.span)?;
                let rets = self.internal_call(c, f, vals, e.span, lib)?;
                self.write_back_storage_params(f, argv, &caps, e.span)?;
                Ok(retype(rets))
            }
            _ => {
                let (g0, env0) = (self.guard.clone(), self.env.clone());
                let mut states = vec![];
                for (c, f, t) in live {
                    self.guard = g0.clone();
                    self.env = env0.clone();
                    self.assume(&format!("(= {} {t})", v.t));
                    let lib = c.kind == ast::ContractKind::Library;
                    let caps = self.storage_arg_caps(f, argv, e.span)?;
                    let rets = self.internal_call(c, f, vals.clone(), e.span, lib)?;
                    self.write_back_storage_params(f, argv, &caps, e.span)?;
                    for (i, r) in rets.into_iter().enumerate() {
                        self.env.insert(format!("@fnret.{i}"), r);
                    }
                    states.push((self.guard.clone(), std::mem::take(&mut self.env)));
                }
                let (g, mut env) = self.merge(states);
                let mut rets = vec![];
                for (i, t) in rtys.iter().enumerate() {
                    let r = env.remove(&format!("@fnret.{i}")).unwrap_or_else(|| self.zero_var(t));
                    rets.push(r);
                }
                self.guard = g;
                self.env = env;
                Ok(retype(rets))
            }
        }
    }

    fn write_back_storage_params(
        &mut self,
        f: &'p Func<'a>,
        args: &[&'a Expr<'a>],
        caps: &[Option<Env>],
        span: Span,
    ) -> R<()> {
        if self.spec {
            return Ok(());
        }
        let outs = std::mem::take(&mut self.storage_param_out);
        let mut k = 0;
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if !Self::writes_back(p, &f.params[i].1) {
                continue;
            }
            let v =
                outs.get(k).cloned().ok_or((span, "internal: storage parameter".to_string()))?;
            k += 1;
            if p.data_location == Some(ast::DataLocation::Storage) {
                if f.is_static() {
                    continue;
                }
                // Back to the location the argument named when the call was made.
                match caps.get(i).cloned().flatten() {
                    Some(cap) => self.with_env(cap, |s| s.assign(args[i], v))?,
                    None => self.assign(args[i], v)?,
                }
                continue;
            }
            // a memory object passed by reference: the caller's name for it sees the writes
            match &args[i].peel_parens().kind {
                ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..) => {
                    self.assign(args[i], v)?
                }
                // a fresh object: nothing of the caller names it
                ExprKind::New(_) | ExprKind::Array(_) | ExprKind::Lit(..) => {}
                ExprKind::Call(callee, _)
                    if matches!(&callee.peel_parens().kind, ExprKind::Member(b, m)
                        if matches!(&b.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == "abi")
                            || (m.as_str() == "concat"
                                && matches!(&b.peel_parens().kind, ExprKind::Type(t)
                                    if matches!(t.kind, ast::TypeKind::Elementary(ast::ElementaryType::Bytes | ast::ElementaryType::String))))) =>
                    {}
                _ if !self.mem_param_written(f, &f.params[i].0) => {}
                _ => {
                    return Err((
                        args[i].span,
                        format!(
                            "memory argument `{}` of `{}` may alias a caller object the callee writes",
                            f.params[i].0, f.name
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Memory references are values in this encoding, so two names for one memory object would
    /// drift apart once either is written. Refuse a function that copies a memory reference into
    /// another name (`b = a`, `S memory s = xs[i]`, a call passing it that may return it) and
    /// then writes through either name.
    fn mem_alias_check(&self, f: &'p Func<'a>) -> R<()> {
        let Some(body) = &f.item.body else {
            return Ok(());
        };
        // memory reference names and their types
        let mut mem: FxHashMap<String, Ty> = FxHashMap::default();
        for (p, (n, ty)) in f.item.header.parameters.iter().zip(&f.params) {
            if Self::mem_ref_param(p, ty) {
                mem.insert(n.clone(), ty.clone());
            }
        }
        for (p, (n, ty)) in f.item.header.returns().iter().zip(&f.rets) {
            if Self::mem_ref_param(p, ty) {
                mem.insert(n.clone(), ty.clone());
            }
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && v.data_location == Some(ast::DataLocation::Memory)
                    && let Some(n) = v.name
                {
                    mem.insert(n.as_str().to_string(), ty_of(self.prog, Some(self.c), &v.ty));
                }
            });
        }
        // The type of an access path rooted at a memory reference, where it is known.
        fn path_ty<'a>(
            vc: &Vc<'_, 'a>,
            mem: &FxHashMap<String, Ty>,
            e: &'a Expr<'a>,
        ) -> Option<Ty> {
            match &e.peel_parens().kind {
                ExprKind::Ident(i) => mem.get(i.as_str()).cloned(),
                ExprKind::Member(b, m) => match path_ty(vc, mem, b)? {
                    Ty::Struct(sn) => vc
                        .prog
                        .struct_fields(&sn)?
                        .iter()
                        .find(|(f, _)| f == m.as_str())
                        .map(|(_, t)| t.clone()),
                    Ty::Arr(..) | Ty::Opaque if m.as_str() == "length" => Some(Ty::Uint(256)),
                    _ => None,
                },
                ExprKind::Index(b, IndexKind::Index(_)) => match path_ty(vc, mem, b)? {
                    Ty::Arr(el, _) => Some(*el),
                    _ => None,
                },
                _ => None,
            }
        }
        // the memory names an expression's value may share an object with
        fn sources<'a>(
            vc: &Vc<'_, 'a>,
            mem: &FxHashMap<String, Ty>,
            e: &'a Expr<'a>,
        ) -> Vec<String> {
            match &e.peel_parens().kind {
                ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..) => {
                    // a value read out of a memory object shares nothing
                    if path_ty(vc, mem, e)
                        .is_some_and(|t| !matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque))
                    {
                        return vec![];
                    }
                    walk::root(e).into_iter().filter(|r| mem.contains_key(r)).collect()
                }
                ExprKind::Call(callee, args) if vc.user_call(callee) => {
                    args.exprs().flat_map(walk::root).filter(|r| mem.contains_key(r)).collect()
                }
                // a struct constructor or an array literal holds references to its members' objects
                ExprKind::Call(callee, args)
                    if matches!(&callee.peel_parens().kind, ExprKind::Ident(i)
                        if vc.prog.resolve_struct(Some(vc.c), None, i.as_str()).is_some())
                        || matches!(&callee.peel_parens().kind, ExprKind::Member(b, m)
                            if matches!(&b.peel_parens().kind, ExprKind::Ident(q)
                                if vc.prog.resolve_struct(Some(vc.c), Some(q.as_str()), m.as_str()).is_some())) =>
                {
                    args.exprs().flat_map(|a| sources(vc, mem, a)).collect()
                }
                ExprKind::Array(xs) => xs.iter().flat_map(|a| sources(vc, mem, a)).collect(),
                ExprKind::Ternary(_, a, b) => {
                    sources(vc, mem, a).into_iter().chain(sources(vc, mem, b)).collect()
                }
                _ => vec![],
            }
        }
        let sources = |e: &'a Expr<'a>| sources(self, &mem, e);
        let mut pairs: Vec<(String, String, Span)> = vec![];
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && let Some(n) = v.name
                    && mem.contains_key(n.as_str())
                    && let Some(i) = v.initializer.as_deref()
                {
                    for r in sources(i) {
                        pairs.push((n.as_str().to_string(), r, s.span));
                    }
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        if let ExprKind::Assign(l, None, r) = &x.kind {
                            // `n = r`; or bytes stored into a memory object (`n.f = r`,
                            // `n[i] = r`), which then shares them (`crate::memalias` follows
                            // struct and array references stored into containers)
                            let into_bytes = !matches!(l.peel_parens().kind, ExprKind::Ident(_))
                                && path_ty(self, &mem, l).is_none_or(|t| t == Ty::Opaque);
                            if matches!(l.peel_parens().kind, ExprKind::Ident(_)) || into_bytes {
                                for n in walk::root(l).into_iter().filter(|n| mem.contains_key(n)) {
                                    for src in sources(r) {
                                        pairs.push((n.clone(), src, x.span));
                                    }
                                }
                            }
                        }
                    })
                });
            });
        }
        let mut scalar_names = FxHashSet::default();
        for (n, _) in f.params.iter().chain(&f.rets) {
            if !mem.contains_key(n) {
                scalar_names.insert(n.clone());
            }
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => {
                    if let Some(id) = v.name
                        && !mem.contains_key(id.as_str())
                    {
                        scalar_names.insert(id.as_str().into());
                    }
                }
                StmtKind::DeclMulti(vs, _) => {
                    for v in vs.iter().filter_map(|x| x.as_ref().unspan()) {
                        if let Some(id) = v.name
                            && !mem.contains_key(id.as_str())
                        {
                            scalar_names.insert(id.as_str().into());
                        }
                    }
                }
                _ => {}
            });
        }
        for (a, b, span) in pairs {
            if a == b {
                continue;
            }
            for n in [&a, &b] {
                if self.name_written(body, n, span, &scalar_names) {
                    return Err((
                        span,
                        format!(
                            "memory reference `{a}` aliases `{b}` and `{n}` is written; aliased memory is not modelled"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Is the object `n` names written in `body`? A write is an assignment to a field or
    /// element rooted at `n` (also `++`, `--` and `delete` of one), assembly that names `n` and
    /// may write through memory, or an internal call whose callee writes the memory parameter `n`
    /// is passed as. Rebinding `n` itself writes no object, and a value read out of `n` (`n.f` of
    /// a value type), an external call (which ABI-copies its arguments) and a builtin write
    /// nothing. The assignment at `except` (the one that made the alias) does not count.
    fn name_written(
        &self,
        body: &'a ast::Block<'a>,
        n: &str,
        except: Span,
        scalar_names: &FxHashSet<String>,
    ) -> bool {
        let mut hit = false;
        // an access path into `n`, not `n` itself
        let into = |l: &'a Expr<'a>| {
            !matches!(l.peel_parens().kind, ExprKind::Ident(_))
                && walk::root(l).iter().any(|r| r == n)
        };
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::Assembly(a) = &s.kind {
                    hit |= yul::asm_names(&a.block).contains(n)
                        && yul::asm_may_write_through(&a.block, scalar_names);
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Assign(..) if x.span == except => {}
                        ExprKind::Assign(l, _, _) => match &l.peel_parens().kind {
                            ExprKind::Tuple(xs) => {
                                for x in xs.iter().filter_map(|x| x.as_ref().unspan()) {
                                    hit |= into(x);
                                }
                            }
                            _ => hit |= into(l),
                        },
                        ExprKind::Unary(op, y) if op.kind.has_side_effects() => hit |= into(y),
                        ExprKind::Delete(y) => hit |= into(y),
                        ExprKind::Call(..) => {
                            // the memory arguments a callee writes through its parameter
                            let saved = std::mem::take(&mut *self.mem_call_writes.borrow_mut());
                            let (mut out, mut all) = (FieldModset::new(), false);
                            self.effects(x, self.c, &mut out, &mut all, &mut FxHashSet::default());
                            let w =
                                std::mem::replace(&mut *self.mem_call_writes.borrow_mut(), saved);
                            hit |= w.iter().any(|(_, r)| r == n);
                        }
                        _ => {}
                    })
                });
            });
        }
        hit
    }

    /// A call that may run user code with a memory argument (not a builtin such as
    /// abi.encode, keccak256 or require).
    fn user_call(&self, callee: &'a Expr<'a>) -> bool {
        match &callee.peel_parens().kind {
            ExprKind::Ident(i) => self.c.funcs.iter().any(|f| f.name == i.as_str()),
            ExprKind::Member(b, m) => {
                let builtin = matches!(&b.peel_parens().kind, ExprKind::Ident(i)
                    if matches!(i.as_str(), "abi" | "type" | "string" | "bytes" | "block" | "msg" | "tx"));
                !builtin && !matches!(m.as_str(), "length" | "push" | "pop" | "concat")
            }
            _ => false,
        }
    }

    /// A parameter whose final value flows back to the caller: a storage pointer, or a memory
    /// reference (arrays, structs, bytes and strings pass by reference to internal functions).
    fn writes_back(p: &ast::VariableDefinition<'_>, ty: &Ty) -> bool {
        p.data_location == Some(ast::DataLocation::Storage) || Self::mem_ref_param(p, ty)
    }

    fn mem_ref_param(p: &ast::VariableDefinition<'_>, ty: &Ty) -> bool {
        p.data_location == Some(ast::DataLocation::Memory)
            && matches!(ty, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque)
    }

    /// May the body of `f` change the memory object its parameter `n` refers to? Syntactic and
    /// conservative: a write rooted at `n`, passing it on to a call, any assembly, or copying the
    /// reference into another variable (which may then write it) all count.
    /// Whether `ty` is a struct whose fields (recursively) are all value types (no arrays,
    /// mappings, or dynamic `bytes`/`string`), so loop-head havoc needs no quantified frame.
    pub(super) fn is_scalar_struct(&self, ty: &Ty) -> bool {
        fn scalar_ty(prog: &Program<'_>, ty: &Ty, depth: usize) -> bool {
            if depth > 16 {
                return false;
            }
            match ty {
                Ty::Bool
                | Ty::Uint(_)
                | Ty::Int(_)
                | Ty::Addr
                | Ty::Contract(_)
                | Ty::Bytes(_)
                | Ty::Enum(..) => true,
                Ty::Struct(sn) => prog
                    .struct_fields(sn)
                    .is_some_and(|fs| fs.iter().all(|(_, fty)| scalar_ty(prog, fty, depth + 1))),
                Ty::Arr(..) | Ty::Map(..) | Ty::Opaque | Ty::Lit | Ty::Fn(_) => false,
            }
        }
        matches!(ty, Ty::Struct(_)) && scalar_ty(self.prog, ty, 0)
    }

    fn mem_param_written(&self, f: &'p Func<'a>, n: &str) -> bool {
        let key: MemWrittenKey =
            (self.c as *const Contract<'a> as usize, f as *const Func<'a> as usize, n.to_string());
        if let Some(&cached) = self.mem_written_cache.borrow().get(&key) {
            return cached;
        }
        if let Some(fp) = self.mem_written_fp.borrow_mut().as_mut() {
            if let Some(&val) = fp.known.get(&key) {
                return val;
            }
            fp.known.insert(key.clone(), false);
            fp.nodes.push((key, f, n.to_string()));
            return false;
        }
        // Compute the least fixpoint over the reachable `(func, param)` dependency component:
        // a recursive cycle that only reads and forwards its memory parameter stays `false`,
        // while any direct write, aliasing escape, or write through a callee propagates to `true`.
        let saved_writes = std::mem::take(&mut *self.mem_call_writes.borrow_mut());
        let mut init_known = FxHashMap::default();
        init_known.insert(key.clone(), false);
        *self.mem_written_fp.borrow_mut() =
            Some(MemWrittenFp { known: init_known, nodes: vec![(key.clone(), f, n.to_string())] });
        loop {
            let mut changed = false;
            let mut idx = 0;
            loop {
                let next = {
                    let fp_ref = self.mem_written_fp.borrow();
                    let fp = fp_ref.as_ref().unwrap();
                    if idx >= fp.nodes.len() { None } else { Some(fp.nodes[idx].clone()) }
                };
                let Some((nk, nf, nn)) = next else { break };
                idx += 1;
                if self.mem_written_fp.borrow().as_ref().unwrap().known[&nk] {
                    continue;
                }
                if self.mem_param_written_inner(nf, &nn) {
                    self.mem_written_fp.borrow_mut().as_mut().unwrap().known.insert(nk, true);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let finished = self.mem_written_fp.borrow_mut().take().unwrap();
        *self.mem_call_writes.borrow_mut() = saved_writes;
        let res = finished.known[&key];
        self.mem_written_cache.borrow_mut().extend(finished.known);
        res
    }

    /// Whether a call through `callee` with `nargs` arguments may return a memory reference
    /// one of its arguments shares: an internal or library function (or one a pointer may hold)
    /// that returns a reference type, or a struct constructor. An external call, a type
    /// conversion and a builtin return none.
    fn may_return_ref(&self, callee: &'a Expr<'a>, nargs: usize) -> bool {
        let refty = |f: &Func<'_>| {
            f.rets.iter().any(|(_, t)| matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque))
        };
        let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
        match &callee.peel_parens().kind {
            ExprKind::Ident(i) => {
                let n = i.as_str();
                if self.prog.resolve_struct(Some(self.c), None, n).is_some() {
                    return true;
                }
                let named: Vec<&Func<'a>> = self
                    .c
                    .funcs
                    .iter()
                    .chain(free)
                    .filter(|f| f.name == n && f.params.len() == nargs)
                    .collect();
                if named.is_empty() {
                    // a builtin or conversion returns no reference; else a pointer
                    return !self.names_no_pointer(n);
                }
                named.into_iter().any(refty)
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                if let ExprKind::Ident(b) = &base.peel_parens().kind {
                    let b = b.as_str();
                    if b == "abi" {
                        return false;
                    }
                    if b == "super" {
                        return self
                            .c
                            .funcs
                            .iter()
                            .chain(self.c.overridden.iter())
                            .any(|f| f.name == m && refty(f));
                    }
                    if let Some(lib) =
                        self.prog.contract(b).filter(|c| c.kind == ast::ContractKind::Library)
                    {
                        return lib
                            .funcs
                            .iter()
                            .any(|f| f.name == m && f.params.len() == nargs && refty(f));
                    }
                }
                let using = self.prog.using_fns(m, nargs);
                if !using.is_empty() {
                    return using.into_iter().any(|(_, f)| refty(f));
                }
                // `T(addr).f(..)`, `addr.call(..)` and the like: external, ABI-copied
                false
            }
            ExprKind::New(_) | ExprKind::Type(_) => false,
            _ => true,
        }
    }

    fn mem_param_written_inner(&self, f: &'p Func<'a>, n: &str) -> bool {
        let Some(body) = &f.item.body else {
            // an interface's function runs only as an external call, which copies its arguments
            return !self
                .prog
                .contract(&f.contract)
                .is_some_and(|c| c.kind == ast::ContractKind::Interface);
        };
        let is_n =
            |e: &Expr<'_>| matches!(&e.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == n);
        let mut scalar_names: FxHashSet<String> = FxHashSet::default();
        let mut ref_names: FxHashSet<String> = FxHashSet::default();
        let is_ref_ty = |t: &Ty| matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque);
        for (name, ty) in f.params.iter().chain(f.rets.iter()) {
            if !name.is_empty() {
                if is_ref_ty(ty) {
                    ref_names.insert(name.clone());
                } else {
                    scalar_names.insert(name.clone());
                }
            }
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => {
                    if let Some(id) = v.name {
                        let ty = self.ty_of_decl(&v.ty);
                        if is_ref_ty(&ty) {
                            ref_names.insert(id.as_str().into());
                        } else {
                            scalar_names.insert(id.as_str().into());
                        }
                    }
                }
                StmtKind::DeclMulti(vs, _) => {
                    for v in vs.iter().filter_map(|x| x.as_ref().unspan()) {
                        if let Some(id) = v.name {
                            let ty = self.ty_of_decl(&v.ty);
                            if is_ref_ty(&ty) {
                                ref_names.insert(id.as_str().into());
                            } else {
                                scalar_names.insert(id.as_str().into());
                            }
                        }
                    }
                }
                _ => {}
            });
        }
        scalar_names.retain(|k| !ref_names.contains(k));
        let mut hit = false;
        let mut out = FieldModset::new();
        let mut all = false;
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::Assembly(a) => {
                        hit |= yul::asm_names(&a.block).contains(n)
                            && yul::asm_may_write_through(&a.block, &scalar_names)
                    }
                    StmtKind::DeclSingle(v) if v.initializer.as_deref().is_some_and(is_n) => {
                        hit = true
                    }
                    StmtKind::DeclMulti(_, e) if walk::root(e).iter().any(|r| r == n) => hit = true,
                    // returning a reference into it makes the caller's result an alias; a
                    // function returning only value types returns copies
                    StmtKind::Return(Some(e))
                        if walk::root(e).iter().any(|r| r == n)
                            && f.rets.iter().any(|(_, t)| {
                                matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque)
                            }) =>
                    {
                        hit = true
                    }
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        // what a callee writes through the parameter `n` is passed as lands in
                        // `out` (`call_effects`)
                        let owner = self.prog.contract(&f.contract).unwrap_or(self.c);
                        self.effects(x, owner, &mut out, &mut all, &mut FxHashSet::default());
                        match &x.kind {
                            ExprKind::Call(callee, args) => {
                                let mut passed = args.exprs().any(is_n);
                                if let ExprKind::Member(b, _) = &callee.peel_parens().kind
                                    && is_n(b)
                                {
                                    passed = true;
                                }
                                // passed on to a call that may hand the reference back (a
                                // struct constructor, a callee returning a reference, a call
                                // through a pointer); an external call copies its arguments
                                if passed && self.may_return_ref(callee, args.len()) {
                                    hit = true;
                                }
                            }
                            ExprKind::Assign(_, _, r) if is_n(r) => hit = true,
                            ExprKind::Ternary(_, a, b) if is_n(a) || is_n(b) => hit = true,
                            _ => {}
                        }
                    })
                });
            });
        }
        hit || out.contains_key(n)
    }

    fn cast(&mut self, ty: Ty, v: Val) -> Val {
        if v.ty == Ty::Lit && !self.spec {
            return Self::val(ty, v.t);
        }
        match (&ty, &v.ty) {
            // Between `bytesN` types the bytes keep their places: a wider type pads on the right,
            // a narrower one keeps the leading bytes. A value of a different width typed as an
            // integer can only be a `bytesM` here, since integers convert to `bytesN` only at
            // their own width.
            (Ty::Bytes(n), Ty::Bytes(m) | Ty::Uint(m)) if n > m => {
                Self::val(ty.clone(), format!("(* {} {})", v.t, num(&pow2((n - m) as u32))))
            }
            (Ty::Bytes(n), Ty::Bytes(m) | Ty::Uint(m)) if n < m => {
                Self::val(ty.clone(), format!("(div {} {})", v.t, num(&pow2((m - n) as u32))))
            }
            // `bytesN(b)` of dynamic bytes keeps their first N bytes, and pads bytes shorter than
            // that with zeros on the right: the leading N bytes of their first word. It is not
            // the bytes themselves, which two values that agree on a prefix would then share.
            // (A literal keeps the constant that stands for it at every type.)
            (Ty::Bytes(n), Ty::Opaque) if !v.t.starts_with("|str.0x") => {
                let w = self.bytes_word(&v.t, "0");
                let t = match 256 - *n as u32 {
                    0 => w,
                    pad => format!("(div {w} {})", num(&pow2(pad))),
                };
                Self::val(ty, t)
            }
            (Ty::Bytes(_), _) | (_, Ty::Bytes(_)) => Self::val(ty, v.t),
            (Ty::Uint(n), Ty::Uint(m)) if n >= m => Self::val(ty, v.t),
            (Ty::Int(n), Ty::Int(m)) if n >= m => Self::val(ty, v.t),
            (Ty::Int(n), Ty::Uint(m)) if n > m => Self::val(ty, v.t),
            (Ty::Uint(_) | Ty::Int(_), Ty::Uint(_) | Ty::Int(_) | Ty::Lit) => {
                let (lo, hi) = ty.bounds().unwrap();
                let t = self.wrapr(&ty, &v.t, &lo, &hi);
                if t == v.t || !self.bound.is_empty() {
                    return Self::val(ty, t);
                }
                // A narrowing conversion the interval analysis cannot settle (`uint128(x)` after
                // a `require(x <= type(uint128).max)`, as in a toUint128) is named, with the
                // equation that it is `x` itself when `x` is in range. Solvers then take the
                // path's bound on `x` straight to the value instead of reasoning about `mod`,
                // which stalls integer queries with nonlinear terms on the path.
                let x = self.def("cast", "Int", &t);
                self.smt.send(&format!(
                    "(assert (=> (and (<= {} {}) (<= {} {})) (= {x} {})))\n",
                    num(&lo),
                    v.t,
                    v.t,
                    num(&hi),
                    v.t
                ));
                Self::val(ty, x)
            }
            _ => Self::val(ty, v.t),
        }
    }

    fn quant(&mut self, _e: &'a Expr<'a>, idx: usize, body: &'a Expr<'a>) -> R<Val> {
        let q = self.prog.quants[idx].clone();
        let mut saved = vec![];
        let mut decls = vec![];
        let mut ranges = vec![];
        for (tytxt, name) in &q.binders {
            let ty = parse_ty_text(tytxt)
                .ok_or((body.span, format!("unknown binder type `{tytxt}`")))?;
            self.n += 1;
            let sym = format!("|{name}!{}|", self.n);
            decls.push(format!("({sym} {})", ty.sort()));
            if let Some(r) = ty.range(&sym) {
                ranges.push(r);
            }
            saved
                .push((name.clone(), self.env.insert(name.clone(), Var { ty, t: sym, len: None })));
            self.bound.push(name.clone());
        }
        let b = self.eval_spec(body);
        for (name, old) in saved.into_iter().rev() {
            self.bound.pop();
            match old {
                Some(v) => self.env.insert(name, v),
                None => self.env.remove(&name),
            };
        }
        let b = b?;
        let rng =
            if ranges.is_empty() { "true".into() } else { format!("(and {})", ranges.join(" ")) };
        let t = if q.forall {
            format!("(forall ({}) (=> {rng} {}))", decls.join(" "), b.t)
        } else {
            format!("(exists ({}) (and {rng} {}))", decls.join(" "), b.t)
        };
        Ok(Self::val(Ty::Bool, t))
    }

    /// The lock condition in the current state: the guard variable, or the guard expression.
    fn lock_term(&mut self) -> Option<R<String>> {
        let c = self.c;
        let (g, _) = c.lock.as_ref()?;
        if let Some(sp) = &c.lock_expr {
            return Some(self.eval_spec(sp.expr).map(|v| v.t));
        }
        self.env.get(g).map(|v| Ok(v.t.clone()))
    }

    fn lock_held(&mut self) -> bool {
        let Some(Ok(t)) = self.lock_term() else {
            return false;
        };
        if self.guard == "false" {
            return true;
        }
        let guard = self.guard.clone();
        matches!(self.smt.check(&guard, &t, &[]), Res::Unsat)
    }

    /// State names (constants included) a guard expression mentions: an entry point that reaches
    /// one of them, through its modifiers and internal calls, is taken to take the lock.
    fn lock_names(&self) -> FxHashSet<String> {
        let mut out = FxHashSet::default();
        if let Some(sp) = &self.c.lock_expr {
            walk::sub_exprs(sp.expr, &mut |x| {
                if let ExprKind::Ident(i) = &x.kind
                    && self.c.state.iter().any(|s| s.name == i.as_str() && !s.ghost)
                {
                    out.insert(i.as_str().to_string());
                }
            });
        }
        out
    }

    /// Whether these statements mention one of `names`, directly or through modifiers and the
    /// internal functions (and `super` targets) they call.
    /// Storage access paths `(root_var, top_level_field)` an lvalue or storage-pointer expression
    /// may refer to. Preserves the first struct field after a root (e.g.
    /// `_getStorage().items[a][b]` -> `("__erc7201_...", Some("items"))`) so disjoint
    /// fields of an ERC-7201 storage struct do not falsely alias in `storage_arg_caps`.
    fn lval_storage_paths(
        &self,
        e: &'a Expr<'a>,
        owner: &'p Contract<'a>,
        seen: &mut FxHashSet<String>,
    ) -> Vec<(String, Option<String>)> {
        match &e.peel_parens().kind {
            ExprKind::Ident(i) => vec![(i.as_str().to_string(), None)],
            ExprKind::Index(b, _) => self.lval_storage_paths(b, owner, seen),
            ExprKind::Member(b, m) => self
                .lval_storage_paths(b, owner, seen)
                .into_iter()
                .map(|(r, f)| (r, Some(f.unwrap_or_else(|| m.as_str().to_string()))))
                .collect(),
            ExprKind::Tuple(xs) => xs
                .iter()
                .filter_map(|x| x.as_ref().unspan())
                .flat_map(|x| self.lval_storage_paths(x, owner, seen))
                .collect(),
            ExprKind::Ternary(_, a, b) => {
                let mut v = self.lval_storage_paths(a, owner, seen);
                v.extend(self.lval_storage_paths(b, owner, seen));
                v
            }
            ExprKind::Call(callee, args) => {
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                let lookup_owner =
                    if owner.kind == ast::ContractKind::Library { owner } else { self.host };
                match &callee.peel_parens().kind {
                    ExprKind::Ident(id) => {
                        let n = id.as_str();
                        let key = format!("{}.{n}/{}", lookup_owner.name, argv.len());
                        if !seen.insert(key) {
                            return vec![("*".into(), None)];
                        }
                        let mut out = vec![];
                        let mut found = false;
                        for f in lookup_owner
                            .funcs
                            .iter()
                            .filter(|f| f.name == n && f.params.len() == argv.len())
                        {
                            found = true;
                            if let Some(sb) = f.spec_body {
                                out.extend(self.lval_storage_paths(sb, lookup_owner, seen));
                            } else if f
                                .item
                                .header
                                .returns()
                                .iter()
                                .any(|p| p.data_location == Some(ast::DataLocation::Storage))
                            {
                                out.extend(self.storage_return_paths(f, lookup_owner, seen));
                            } else {
                                out.push(("*".into(), None));
                            }
                        }
                        if !found || out.is_empty() { vec![("*".into(), None)] } else { out }
                    }
                    ExprKind::Member(base, m) => {
                        if let ExprKind::Ident(lib_id) = &base.peel_parens().kind
                            && let Some(lib) = self
                                .prog
                                .contract(lib_id.as_str())
                                .filter(|c| c.kind == ast::ContractKind::Library)
                        {
                            let mut out = vec![];
                            for f in lib
                                .funcs
                                .iter()
                                .filter(|f| f.name == m.as_str() && f.params.len() == argv.len())
                            {
                                if let Some(sb) = f.spec_body {
                                    out.extend(self.lval_storage_paths(sb, lib, seen));
                                } else if let Some((pidx, _)) =
                                    crate::prog::extract_lib_slot_accessor(f)
                                    && let Some(arg) = argv.get(pidx)
                                    && let Some(val) = crate::prog::eval_const_slot(
                                        arg,
                                        owner,
                                        &self.prog.contracts,
                                        0,
                                    )
                                    && let Some((sv_name, _, _)) = self.host.slot_vars.get(&val)
                                {
                                    out.push((sv_name.clone(), None));
                                } else {
                                    out.push(("*".into(), None));
                                }
                            }
                            if !out.is_empty() {
                                return out;
                            }
                        }
                        vec![("*".into(), None)]
                    }
                    _ => vec![("*".into(), None)],
                }
            }
            _ => vec![],
        }
    }

    fn storage_paths_overlap(a: &(String, Option<String>), b: &(String, Option<String>)) -> bool {
        if a.0 == "*" || b.0 == "*" {
            return true;
        }
        a.0 == b.0 && (a.1.is_none() || b.1.is_none() || a.1 == b.1)
    }

    /// Whether `stmts` (or functions they call) in `owner` may access any storage location
    /// overlapping `targets` (`(root_name, top_field)`).
    fn reaches_storage_paths(
        &self,
        owner: &'p Contract<'a>,
        stmts: Vec<&'a Stmt<'a>>,
        targets: &[(String, Option<String>)],
        seen: &mut FxHashSet<String>,
    ) -> bool {
        let overlaps_any = |p: &(String, Option<String>)| -> bool {
            targets.iter().any(|t| Self::storage_paths_overlap(p, t))
        };
        // Local storage aliases declared or assigned in `stmts`.
        let local_aliases = self.alias_paths(&stmts, &[], owner);
        let getter_root = |e: &'a Expr<'a>| -> Option<String> {
            let ExprKind::Call(callee, args) = &e.peel_parens().kind else { return None };
            match &callee.peel_parens().kind {
                ExprKind::Ident(id) if args.is_empty() => {
                    let g = owner
                        .funcs
                        .iter()
                        .find(|f| f.name == id.as_str() && f.params.is_empty())?;
                    let ExprKind::Ident(root) = &g.spec_body?.peel_parens().kind else {
                        return None;
                    };
                    Some(root.as_str().to_string())
                }
                ExprKind::Member(base, m) => {
                    let ExprKind::Ident(lib_id) = &base.peel_parens().kind else { return None };
                    let lib = self
                        .prog
                        .contract(lib_id.as_str())
                        .filter(|c| c.kind == ast::ContractKind::Library)?;
                    let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                    let g = lib
                        .funcs
                        .iter()
                        .find(|f| f.name == m.as_str() && f.params.len() == argv.len())?;
                    if let Some(sb) = g.spec_body
                        && let ExprKind::Ident(root) = &sb.peel_parens().kind
                    {
                        return Some(root.as_str().to_string());
                    }
                    if let Some((pidx, _)) = crate::prog::extract_lib_slot_accessor(g)
                        && let Some(arg) = argv.get(pidx)
                        && let Some(val) =
                            crate::prog::eval_const_slot(arg, owner, &self.prog.contracts, 0)
                        && let Some((sv_name, _, _)) = self.host.slot_vars.get(&val)
                    {
                        return Some(sv_name.clone());
                    }
                    None
                }
                _ => None,
            }
        };
        let mut state: (bool, Vec<(&'p Contract<'a>, String)>) = (false, vec![]);
        fn visit<'p, 'a>(
            vc: &Vc<'p, 'a>,
            owner: &'p Contract<'a>,
            x: &'a Expr<'a>,
            local_aliases: &FxHashMap<String, Vec<(String, Option<String>)>>,
            overlaps_any: &impl Fn(&(String, Option<String>)) -> bool,
            getter_root: &impl Fn(&'a Expr<'a>) -> Option<String>,
            state: &mut (bool, Vec<(&'p Contract<'a>, String)>),
        ) {
            if state.0 {
                return;
            }
            match &x.peel_parens().kind {
                ExprKind::Member(base, m) => {
                    let field = m.as_str().to_string();
                    if let Some(root) = getter_root(base) {
                        if overlaps_any(&(root, Some(field))) {
                            state.0 = true;
                        }
                        return;
                    }
                    if let ExprKind::Ident(id) = &base.peel_parens().kind {
                        if let Some(ps) = local_aliases.get(id.as_str()) {
                            for (r, f) in ps {
                                if overlaps_any(&(
                                    r.clone(),
                                    Some(f.clone().unwrap_or_else(|| field.clone())),
                                )) {
                                    state.0 = true;
                                }
                            }
                            return;
                        }
                        if owner.state.iter().any(|s| s.name == id.as_str()) {
                            if overlaps_any(&(id.as_str().to_string(), Some(field))) {
                                state.0 = true;
                            }
                            return;
                        }
                    }
                    visit(vc, owner, base, local_aliases, overlaps_any, getter_root, state);
                }
                ExprKind::Ident(i) => {
                    if let Some(ps) = local_aliases.get(i.as_str()) {
                        if ps.iter().any(overlaps_any) {
                            state.0 = true;
                        }
                    } else if overlaps_any(&(i.as_str().to_string(), None)) {
                        state.0 = true;
                    }
                }
                ExprKind::Call(callee, args) => {
                    for a in args.exprs() {
                        visit(vc, owner, a, local_aliases, overlaps_any, getter_root, state);
                    }
                    if let Some(root) = getter_root(x) {
                        if overlaps_any(&(root, None)) {
                            state.0 = true;
                        }
                        return;
                    }
                    match &callee.peel_parens().kind {
                        ExprKind::Ident(i) => state.1.push((owner, i.as_str().to_string())),
                        ExprKind::Member(b, m) if matches!(&b.kind, ExprKind::Ident(i) if i.name == sym::super_) =>
                        {
                            state.1.push((owner, m.as_str().to_string()));
                        }
                        ExprKind::Member(b, m) => {
                            visit(vc, owner, b, local_aliases, overlaps_any, getter_root, state);
                            if let ExprKind::Ident(i) = &b.kind
                                && let Some(target_c) = vc.prog.contract(i.as_str()).filter(|c| {
                                    matches!(
                                        c.kind,
                                        ast::ContractKind::Contract
                                            | ast::ContractKind::AbstractContract
                                            | ast::ContractKind::Library
                                    )
                                })
                            {
                                let lookup = if target_c.kind == ast::ContractKind::Library {
                                    target_c
                                } else {
                                    owner
                                };
                                state.1.push((lookup, m.as_str().to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {
                    walk::sub_exprs_direct(x, &mut |sub| {
                        visit(vc, owner, sub, local_aliases, overlaps_any, getter_root, state);
                    });
                }
            }
        }
        for s in &stmts {
            walk::all_stmts(s, &mut |st| {
                // Initializer of a storage-pointer local only binds the alias; accesses through it
                // are checked where the local is used, though sub-expressions like index arguments
                // are still visited.
                if let StmtKind::DeclSingle(v) = &st.kind
                    && v.data_location == Some(ast::DataLocation::Storage)
                    && let Some(n) = v.name
                    && local_aliases.contains_key(n.as_str())
                {
                    if let Some(init) = &v.initializer {
                        walk::sub_exprs(init, &mut |sub| {
                            if let ExprKind::Index(_, IndexKind::Index(Some(ix))) = &sub.kind {
                                visit(
                                    self,
                                    owner,
                                    ix,
                                    &local_aliases,
                                    &overlaps_any,
                                    &getter_root,
                                    &mut state,
                                );
                            }
                        });
                    }
                    return;
                }
                walk::stmt_exprs(st, &mut |e| {
                    visit(self, owner, e, &local_aliases, &overlaps_any, &getter_root, &mut state);
                });
            });
        }
        let (hit, calls) = state;
        if hit {
            return true;
        }
        for (target_c, n) in calls {
            for g in target_c.funcs.iter().chain(target_c.overridden.iter()).filter(|g| g.name == n)
            {
                let key = format!("{}.{}/{}", g.contract, g.name, g.params.len());
                if !seen.insert(key) {
                    continue;
                }
                if let Some(sb) = g.spec_body
                    && let ExprKind::Ident(id) = &sb.peel_parens().kind
                    && overlaps_any(&(id.as_str().to_string(), None))
                {
                    return true;
                }
                let next_owner = self.prog.contract(&g.contract).unwrap_or(target_c);
                if self.reaches_storage_paths(next_owner, self.fn_stmts(g), targets, seen) {
                    return true;
                }
            }
        }
        false
    }

    fn reaches_names(
        &self,
        stmts: Vec<&'a Stmt<'a>>,
        names: &FxHashSet<String>,
        seen: &mut FxHashSet<String>,
    ) -> bool {
        let targets: Vec<(String, Option<String>)> =
            names.iter().map(|n| (n.clone(), None)).collect();
        self.reaches_storage_paths(self.c, stmts, &targets, seen)
    }

    /// A function's body statements followed by its modifiers' bodies.
    fn fn_stmts(&self, f: &'p Func<'a>) -> Vec<&'a Stmt<'a>> {
        let mut stmts: Vec<&'a Stmt<'a>> = vec![];
        if let Some(b) = &f.item.body {
            stmts.extend(b.stmts.iter());
        }
        for m in f.item.header.modifiers.iter() {
            if let Some(md) = self.c.modifiers.get(m.name.last().as_str())
                && let Some(b) = &md.body
            {
                stmts.extend(b.stmts.iter());
            }
        }
        stmts
    }

    /// Obligation behind `@custom:reentrancy-guard`: with the lock held, this entry point reverts.
    pub(crate) fn verify_lock(&mut self, f: &'p Func<'a>) -> FnReport {
        let (g, gspan) = self.c.lock.clone().unwrap();
        self.smt.send(&format!(
            "(push 1)
; ===== lock {}.{}
",
            self.c.name, f.name
        ));
        self.clear_scope();
        self.smt.clear_error();
        self.fails.clear();
        self.checks = 1;
        self.broadcast_on.clear();
        // no grounded queries here: quantified facts are assumed as they are
        self.smt.qon = false;
        self.qfacts.clear();
        let r = (|| -> R<()> {
            let lemmas = broadcast::active(self.prog, self.c, f)?;
            self.broadcast(lemmas, true)?;
            self.init_env(false)?;
            for (n, ty) in &f.params {
                let v = self.fresh_var(n, ty);
                self.env.insert(n.clone(), v);
            }
            for (n, ty) in &f.rets {
                let z = self.zero_var(ty);
                self.env.insert(n.clone(), z);
            }
            let lt = self.lock_term().unwrap_or_else(|| {
                Err((gspan, format!("reentrancy guard `{g}` is not a state variable")))
            })?;
            self.assume(&lt);
            // An entry point that never touches the lock can run under it (reentered from a call
            // the contract makes while locked): instead of reverting, it must keep every
            // `@custom:lock-stable` property, starting from a state satisfying the invariants.
            let open = self.lock_open(f);
            let c = self.c;
            let mut pre = vec![];
            if open {
                for inv in &c.invariants {
                    let v = self.eval_spec(inv.expr)?;
                    self.assume(&v.t);
                }
                for p in &c.lock_stable {
                    pre.push(self.eval_spec(p.expr)?.t);
                }
            }
            self.old = Some(self.env.clone());
            self.frames.push(Frame { rets: f.rets.clone(), exits: vec![] });
            self.exec_fn_body(f, 0)?;
            let fr = self.frames.pop().unwrap();
            let mut st = fr.exits;
            st.push((self.guard.clone(), self.env.clone()));
            let (gd, e) = self.merge(st);
            self.guard = gd;
            self.env = e;
            if open {
                self.checks = c.lock_stable.len();
                for (p, pre) in c.lock_stable.iter().zip(pre) {
                    let v = self.eval_spec(p.expr)?;
                    self.check(
                        &format!("(=> {pre} {})", v.t),
                        "lock-stable property not preserved by an entry point callable under the reentrancy lock",
                        p.span,
                        Some(p),
                    );
                }
            } else {
                self.check(
                    "false",
                    &format!("entry point does not revert while reentrancy guard `{g}` is held"),
                    f.item.header.span,
                    None,
                );
            }
            Ok(())
        })();
        self.smt.send(
            "(pop 1)
",
        );
        FnReport {
            name: format!("{}.{} [reentrancy guard]", self.c.name, f.name),
            checks: self.checks,
            fails: std::mem::take(&mut self.fails),
            unsupported: r.err(),
            warnings: vec![],
            inferred: vec![],
        }
    }

    /// The code length term `(sv_blen (sv_code addr __code_epoch))` for `addr`, matching
    /// `addr.code.length`. Also asserts that the zero address has empty code at this epoch.
    fn code_len(&mut self, addr: &str) -> Option<String> {
        let ep =
            self.env.get("__code_epoch").or_else(|| self.env.get("@host.__code_epoch"))?.t.clone();
        self.declare_fun("sv_code", 2, "Int");
        self.declare_fun("sv_blen", 1, "Int");
        if self.declared_funs.insert(format!("sv_code_zero/{ep}")) {
            self.smt.send(&format!("(assert (= (sv_blen (sv_code 0 {ep})) 0))\n"));
        }
        let len = format!("(sv_blen (sv_code {addr} {ep}))");
        if self.bound.is_empty() {
            self.smt.send(&format!("(assert {})\n", Ty::Uint(256).range(&len).unwrap()));
        }
        Some(len)
    }

    /// Where this contract's balance can't cover sending `v`, when the balance is tracked.
    fn unfunded(&mut self, v: &str) -> Option<String> {
        if self.in_library() {
            let v = v.to_string();
            return self.with_host(|s| s.unfunded(&v));
        }
        let (bal, this) = (self.env.get("__balance")?, self.env.get("this")?);
        Some(format!("(< (select {} {}) {v})", bal.t, this.t))
    }

    fn send_value(&mut self, v: &str, ok: Option<&str>) {
        if self.in_library() {
            let v = v.to_string();
            let ok = ok.map(|o| o.to_string());
            return self.with_host(|s| s.send_value(&v, ok.as_deref()));
        }
        let (Some(bal), Some(this)) =
            (self.env.get("__balance").cloned(), self.env.get("this").cloned())
        else {
            return;
        };
        let enough = format!("(>= (select {} {}) {v})", bal.t, this.t);
        let debited = format!("(store {} {} (- (select {} {}) {v}))", bal.t, this.t, bal.t, this.t);
        let nb = match ok {
            Some(ok) => {
                self.assume(&format!("(=> {ok} {enough})"));
                format!("(ite {ok} {debited} {})", bal.t)
            }
            None => {
                self.assume(&enough);
                debited
            }
        };
        self.bind("__balance", bal.ty.clone(), Self::val(bal.ty, nb));
    }

    /// An entry point that can run while the reentrancy lock is held: its body and modifiers never
    /// mention the lock variable. Every other non-view entry point must be proven to revert under
    /// the lock (verify_lock).
    /// An internal function without its own contract that some function of the contract calls:
    /// it is inlined, and so checked, at every call site; a standalone run would start from an
    /// arbitrary state no caller produces.
    pub(crate) fn inlined_only(&self, f: &'p Func<'a>) -> bool {
        if f.is_entry() || f.has_contract() || f.name == "constructor" {
            return false;
        }
        let mut called = false;
        let bodies = self
            .c
            .funcs
            .iter()
            .filter_map(|g| g.item.body.as_ref())
            .chain(self.c.modifiers.values().filter_map(|m| m.body.as_ref()));
        for b in bodies {
            for s in b.stmts.iter() {
                walk::all_stmts(s, &mut |s| {
                    walk::stmt_exprs(s, &mut |e| {
                        walk::sub_exprs(e, &mut |x| {
                            if let ExprKind::Call(c, _) = &x.kind
                                && matches!(&c.kind, ExprKind::Ident(i) if i.as_str() == f.name)
                            {
                                called = true;
                            }
                        })
                    });
                });
            }
        }
        called
    }

    pub(crate) fn lock_open(&self, f: &'p Func<'a>) -> bool {
        let Some((g, _)) = &self.c.lock else {
            return false;
        };
        if !f.is_entry() || f.is_static() || f.name == "constructor" {
            return false;
        }
        if self.c.lock_expr.is_some() {
            let names = self.lock_names();
            return !self.reaches_names(self.fn_stmts(f), &names, &mut FxHashSet::default());
        }
        // the plain-variable form: an entry point is under the lock when its body or modifiers
        // reach the variable, directly or through internal calls (such as _lock() in a modifier);
        // every such entry point is then proven to revert while the lock is held (verify_lock)
        let names: FxHashSet<String> = [g.clone()].into_iter().collect();
        !self.reaches_names(self.fn_stmts(f), &names, &mut FxHashSet::default())
    }

    /// addr.transfer(v) / addr.send(v): moves v wei out of this contract (2300 gas: no reentry).
    /// Counts a call this frame makes in the built-in counters (`prog::CALL_GHOSTS`) the
    /// contract declares: `kind` is the opcode's counter, `value` the value a CALL or CALLCODE
    /// carries.
    fn count_call(&mut self, kind: &str, target: &str, value: Option<&str>) {
        if self.spec {
            return;
        }
        if self.in_library() {
            return self.with_host(|s| s.count_call(kind, target, value));
        }
        let bump = |s: &mut Self, name: &str, by: &str| {
            if let Some(m) = s.env.get(name).cloned() {
                let t = format!("(store {0} {target} (+ (select {0} {target}) {by}))", m.t);
                let t = s.def(name, &m.ty.sort(), &t);
                s.env.insert(name.to_string(), Var { ty: m.ty, t, len: None });
            }
        };
        bump(self, kind, "1");
        if let Some(v) = value
            && v != "0"
        {
            bump(self, "__valuecalls", &format!("(ite (= {v} 0) 0 1)"));
        }
    }

    /// Whether the verified frame tracks `__selector_calls`.
    pub(super) fn has_selector_calls(&self) -> bool {
        if self.in_library() {
            self.env.contains_key("@host.__selector_calls")
        } else {
            self.env.contains_key("__selector_calls")
        }
    }

    /// Records wei `v` transferred out of this frame to `target` (when `ok` is `None`, the
    /// transfer succeeded unconditionally on the current path; when `Some(ok)`, only when `ok`
    /// is true).
    pub(super) fn record_value_sent(&mut self, target: &str, v: &str, ok: Option<&str>) {
        if self.spec || v == "0" {
            return;
        }
        if self.in_library() {
            let target = target.to_string();
            let v = v.to_string();
            let ok = ok.map(str::to_string);
            return self.with_host(|s| s.record_value_sent(&target, &v, ok.as_deref()));
        }
        if let Some(m) = self.env.get("__value_sent").cloned() {
            let delta = match ok {
                Some(ok) => format!("(ite {ok} {v} 0)"),
                None => v.to_string(),
            };
            let t = format!("(store {0} {target} (+ (select {0} {target}) {delta}))", m.t);
            let t = self.def("__value_sent", &m.ty.sort(), &t);
            self.env.insert("__value_sent".to_string(), Var { ty: m.ty, t, len: None });
        }
    }

    /// Records a call to `target` carrying 4-byte selector `sel` in `__selector_calls`.
    pub(super) fn record_selector_call(&mut self, target: &str, sel: SelectorKind) {
        if self.spec || matches!(sel, SelectorKind::None) {
            return;
        }
        if self.in_library() {
            let target = target.to_string();
            return self.with_host(|s| s.record_selector_call(&target, sel));
        }
        let Some(m) = self.env.get("__selector_calls").cloned() else {
            return;
        };
        let inner = format!("(select {} {target})", m.t);
        let next = match sel {
            SelectorKind::None => return,
            SelectorKind::Exact(s) => {
                let bumped = format!("(store {inner} {s} (+ (select {inner} {s}) 1))");
                format!("(store {} {target} {bumped})", m.t)
            }
            SelectorKind::Unknown => {
                let has = self.decl("call_has_sel", &Ty::Bool);
                let unk = self.decl("call_sel", &Ty::Bytes(32));
                let bumped = format!("(store {inner} {unk} (+ (select {inner} {unk}) 1))");
                format!("(store {} {target} (ite {has} {bumped} {inner}))", m.t)
            }
        };
        let t = self.def("__selector_calls", &m.ty.sort(), &next);
        self.env.insert("__selector_calls".to_string(), Var { ty: m.ty, t, len: None });
    }

    fn transfer_send(&mut self, m: &str, to: &str, v: Val) -> R<Vec<Val>> {
        self.count_call("__calls", to, Some(&v.t));
        let (Some(bal), Some(this)) =
            (self.env.get("__balance").cloned(), self.env.get("this").cloned())
        else {
            if m == "send" {
                let ok = self.decl("send", &Ty::Bool);
                self.record_value_sent(to, &v.t, Some(&ok));
                return Ok(vec![Self::val(Ty::Bool, ok)]);
            }
            self.reverts_if("true");
            self.record_value_sent(to, &v.t, None);
            return Ok(vec![]);
        };
        let enough = format!("(>= (select {} {}) {})", bal.t, this.t, v.t);
        let debited =
            format!("(store {} {} (- (select {} {}) {}))", bal.t, this.t, bal.t, this.t, v.t);
        let moved = format!("(store {debited} {} (+ (select {debited} {}) {}))", to, to, v.t);
        if m == "transfer" {
            self.reverts_if(&format!("(not {enough})"));
            // The recipient's code may revert, which reverts the transfer.
            self.reverts_if("true");
            self.assume(&enough);
            self.bind("__balance", bal.ty.clone(), Self::val(bal.ty, moved));
            self.record_value_sent(to, &v.t, None);
            Ok(vec![])
        } else {
            let ok = self.decl("send", &Ty::Bool);
            self.assume(&format!("(=> {ok} {enough})"));
            self.bind(
                "__balance",
                bal.ty.clone(),
                Self::val(bal.ty.clone(), format!("(ite {ok} {moved} {})", bal.t)),
            );
            self.record_value_sent(to, &v.t, Some(&ok));
            Ok(vec![Self::val(Ty::Bool, ok)])
        }
    }

    fn in_library(&self) -> bool {
        self.c.kind == ast::ContractKind::Library && self.host.kind != ast::ContractKind::Library
    }

    /// Run f in the verified contract's own scope (its state under its own names, its invariants
    /// and lock), from inside library code, and carry its state changes back.
    fn with_host<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let host = self.host;
        let saved_c = std::mem::replace(&mut self.c, host);
        let saved = std::mem::take(&mut self.env);
        let saved_aliases = std::mem::take(&mut self.aliases);
        let saved_slocals = std::mem::take(&mut self.slocals);
        let saved_alias_env = std::mem::take(&mut self.alias_env);
        let saved_alias_owner = std::mem::take(&mut self.alias_owner);
        for (k, v) in &saved {
            if let Some(n) = k.strip_prefix("@host.") {
                self.env.insert(n.to_string(), v.clone());
            } else if k.contains('.') || k == "this" {
                self.env.insert(k.clone(), v.clone());
            }
        }
        let r = f(self);
        let inner = std::mem::replace(&mut self.env, saved);
        for (k, v) in inner {
            let hk = format!("@host.{k}");
            if self.env.contains_key(&hk) {
                if crate::prog::CALL_GHOSTS.contains(&k.as_str()) && self.env.contains_key(&k) {
                    self.env.insert(k, v.clone());
                }
                self.env.insert(hk, v);
            } else if k.contains('.') && self.env.contains_key(&k) {
                self.env.insert(k, v);
            }
        }
        self.aliases = saved_aliases;
        self.slocals = saved_slocals;
        self.alias_env = saved_alias_env;
        self.alias_owner = saved_alias_owner;
        self.c = saved_c;
        r
    }

    /// Code at some address may have changed (see `__code_epoch`).
    fn bump_code_epoch(&mut self) {
        if let Some(ep) = self.env.get("__code_epoch").cloned() {
            let ne = self.fresh_var("__code_epoch", &ep.ty);
            self.bind("__code_epoch", ep.ty.clone(), ne);
        }
    }

    fn external_call(&mut self, rets: Vec<Ty>, is_static: bool, span: Span) -> R<Vec<Val>> {
        if self.in_library() {
            return self.with_host(|s| s.external_call(rets, is_static, span));
        }
        self.call_value = None;
        if !is_static {
            self.bump_code_epoch();
            // outside code may run: it may change what code the created addresses hold
            self.known_code.clear();
        }
        let in_ctor = self.cur_fn.as_ref().is_some_and(|(_, n)| n == "constructor");
        if !self.spec && is_static && !in_ctor && !self.c.invariants.is_empty() {
            let c = self.c;
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(
                items,
                "contract invariant must hold before a static external call (read-only reentrancy)",
                span,
            );
        }
        let locked = !self.spec && !is_static && self.lock_held();
        // Entry points the callee can still reach under the lock: the invariants must hold before
        // the call, and afterwards everything those entry points may write is unknown (each of
        // them preserves the invariants, which are proved separately).
        let open: Vec<&'p Func<'a>> = if locked {
            self.c.funcs.iter().filter(|f| self.lock_open(f)).collect()
        } else {
            vec![]
        };
        let mut stable_pre = vec![];
        if locked && !open.is_empty() {
            let c = self.c;
            for p in &c.lock_stable {
                stable_pre.push(self.eval_spec(p.expr)?.t);
            }
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(items, "contract invariant must hold before an external call (entry points without the reentrancy lock can still run)", span);
        } else if locked && !in_ctor && !self.c.invariants.is_empty() {
            // Even when every mutating entry point is behind the lock, the callee can still
            // reenter view entry points, which assume the contract invariants.
            let c = self.c;
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(
                items,
                "contract invariant must hold before an external call (read-only reentrancy)",
                span,
            );
        }
        if locked {
            // Under a reentrancy lock the callee cannot run our code, but it can still force ETH
            // on us (selfdestruct), and other accounts' balances change arbitrarily: our balance
            // can only grow.
            if let (Some(bal), Some(this)) =
                (self.env.get("__balance").cloned(), self.env.get("this").cloned())
            {
                let nb = self.fresh_var("__balance", &bal.ty);
                self.assume(&format!(
                    "(>= (select {} {}) (select {} {}))",
                    nb.t, this.t, bal.t, this.t
                ));
                self.bind("__balance", bal.ty.clone(), nb);
            }
            if !open.is_empty() {
                let pre_call = self.env.clone();
                let mut seen = FxHashSet::default();
                let mut names: Option<BTreeSet<String>> = Some(BTreeSet::new());
                self.lock_modset.set(true);
                for f in &open {
                    match (self.modset(f, &mut seen), names.as_mut()) {
                        (Some(m), Some(n)) => n.extend(m),
                        _ => names = None,
                    }
                }
                self.lock_modset.set(false);
                let c = self.c;
                for sv in c.state.iter().filter(|s| {
                    !s.constant
                        && !s.immutable
                        && s.name != "__time"
                        && !c.frame_ghosts.contains(&s.name)
                }) {
                    if names.as_ref().is_none_or(|n| n.contains(&sv.name)) {
                        let v = self.fresh_var(&sv.name, &sv.ty);
                        self.env.insert(sv.name.clone(), v);
                    }
                }
                for inv in &c.invariants {
                    let v = self.eval_spec(inv.expr)?;
                    self.assume(&v.t);
                }
                for (p, pre) in c.lock_stable.iter().zip(&stable_pre) {
                    let v = self.eval_spec(p.expr)?;
                    self.assume(&format!("(=> {pre} {})", v.t));
                }
                self.assume_call_stable(pre_call)?;
            }
        }
        if !self.spec && !is_static && !locked {
            let c = self.c;
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(
                items,
                "contract invariant must hold before an external call (reentrancy)",
                span,
            );
            let pre_call = self.env.clone();
            // reentrant calls run in this transaction, at this block.timestamp: __time is
            // unchanged; they run in frames of their own, so this frame's ghosts are unchanged too
            for sv in c.state.iter().filter(|s| {
                !s.constant
                    && !s.immutable
                    && s.name != "__time"
                    && !c.frame_ghosts.contains(&s.name)
            }) {
                let v = self.fresh_var(&sv.name, &sv.ty);
                self.env.insert(sv.name.clone(), v);
            }
            for inv in &c.invariants {
                let v = self.eval_spec(inv.expr)?;
                self.assume(&v.t);
            }
            self.assume_call_stable(pre_call)?;
        }
        Ok(rets.iter().map(|t| self.fresh_var("ext_ret", t)).collect())
    }

    /// A `delegatecall` executes arbitrary external code directly in this contract's storage
    /// context (bypassing entry points and any reentrancy lock). It may mutate any non-constant,
    /// non-immutable contract storage, raw/transient storage, ETH balance, and code epoch, and does
    /// not necessarily preserve contract invariants, `lock-stable`, or `call-stable` relations.
    pub(super) fn delegate_call(&mut self, rets: Vec<Ty>, span: Span) -> R<Vec<Val>> {
        if self.in_library() {
            return self.with_host(|s| s.delegate_call(rets, span));
        }
        self.call_value = None;
        if self.spec {
            return Ok(rets.iter().map(|t| self.fresh_var("ext_ret", t)).collect());
        }
        self.bump_code_epoch();
        self.known_code.clear();
        let in_ctor = self.cur_fn.as_ref().is_some_and(|(_, n)| n == "constructor");
        if !in_ctor && !self.c.invariants.is_empty() {
            let c = self.c;
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_spec(inv.expr)?.t, inv));
            }
            self.check_invs(
                items,
                "contract invariant must hold before an external call (reentrancy)",
                span,
            );
        }
        let c = self.c;
        for sv in c.state.iter().filter(|s| {
            !s.constant
                && !s.immutable
                && s.name != "__time"
                && !c.frame_ghosts.contains(&s.name)
                && !crate::prog::CALL_GHOSTS.contains(&s.name.as_str())
        }) {
            let v = self.fresh_var(&sv.name, &sv.ty);
            self.env.insert(sv.name.clone(), v);
        }
        for raw in ["__raw", "__traw", "__balance"] {
            if let Some(cur) = self.env.get(raw).cloned() {
                let v = self.fresh_var(raw, &cur.ty);
                self.env.insert(raw.into(), v);
            }
        }
        Ok(rets.iter().map(|t| self.fresh_var("ext_ret", t)).collect())
    }

    /// After an external call that may reenter, from the state `pre` before it: every
    /// `@custom:call-stable` relation holds between `pre` (its `old`) and the state now. The
    /// callee changes this contract's state only through whole runs of its entry points, each
    /// of which keeps the relation (proved at its exit, by induction on the reentrancy depth),
    /// and the relation is reflexive (no run) and transitive (several runs).
    fn assume_call_stable(&mut self, pre: Env) -> R<()> {
        let c = self.c;
        if c.call_stable.is_empty() {
            return Ok(());
        }
        let saved = self.old.replace(pre);
        let r = (|| -> R<()> {
            for rel in &c.call_stable {
                let v = self.eval_spec(rel.expr)?;
                self.assume(&v.t);
            }
            Ok(())
        })();
        self.old = saved;
        r
    }

    /// The `@custom:call-stable` relations are preorders: reflexive and transitive over any
    /// states of the contract (checked from the exit of every entry point).
    fn check_call_stable_preorder(&mut self, span: Span) -> R<()> {
        let c = self.c;
        let saved_env = self.env.clone();
        let saved_old = self.old.take();
        let saved_guard = std::mem::replace(&mut self.guard, "true".into());
        let r = (|| -> R<()> {
            let mut states = vec![];
            for _ in 0..3 {
                let mut e = saved_env.clone();
                for sv in c.state.iter().filter(|s| !s.constant && !s.immutable) {
                    let v = self.fresh_var(&sv.name, &sv.ty);
                    e.insert(sv.name.clone(), v);
                }
                states.push(e);
            }
            let at = |s: &mut Self, from: usize, to: usize, rel: &'p Spec<'a>| -> R<String> {
                s.old = Some(states[from].clone());
                s.env = states[to].clone();
                Ok(s.eval_spec(rel.expr)?.t)
            };
            for rel in &c.call_stable {
                let refl = at(self, 0, 0, rel)?;
                let (r01, r12, r02) =
                    (at(self, 0, 1, rel)?, at(self, 1, 2, rel)?, at(self, 0, 2, rel)?);
                self.check(&refl, "call-stable relation must be reflexive", span, Some(rel));
                self.check(
                    &format!("(=> (and {r01} {r12}) {r02})"),
                    "call-stable relation must be transitive",
                    span,
                    Some(rel),
                );
            }
            Ok(())
        })();
        self.env = saved_env;
        self.old = saved_old;
        self.guard = saved_guard;
        r
    }

    /// A view call's results as a function of the call (contract, function, target and
    /// arguments) and of the world it reads: this contract's state, raw storage, ETH balances
    /// and the code epoch (which outside code moves). Two view calls in the same world, in the
    /// body or in a spec, then answer alike; any write between them changes the world value.
    fn deterministic_view(
        &mut self,
        cn: &str,
        m: &str,
        target: &Var,
        args: &[Val],
        out: &mut [Val],
    ) {
        let view_ty = |ty: &Ty| match ty {
            Ty::Uint(_)
            | Ty::Bytes(_)
            | Ty::Int(_)
            | Ty::Bool
            | Ty::Addr
            | Ty::Contract(_)
            | Ty::Enum(..)
            | Ty::Opaque => true,
            Ty::Struct(sn) => self.prog.struct_fields(sn).is_some(),
            _ => false,
        };
        if !self.bound.is_empty()
            || !view_ty(&target.ty)
            || !args.iter().all(|a| view_ty(&a.ty))
            || !out.iter().all(|o| view_ty(&o.ty))
        {
            return;
        }
        // library code inlined into the verified contract runs in its context: the world is the
        // host's state, which the library holds as `@host.` names
        let (owner, prefix) = if self.in_library() { (self.host, "@host.") } else { (self.c, "") };
        let mut names: Vec<String> = owner
            .state
            .iter()
            .filter(|s| {
                !s.constant
                    && !s.immutable
                    && (!s.ghost || s.name == "__balance" || s.name == "__code_epoch")
            })
            .map(|s| s.name.clone())
            .collect();
        names.push("__raw".into());
        names.push("__traw".into());
        let world: Vec<Var> =
            names.iter().filter_map(|n| self.env.get(&format!("{prefix}{n}")).cloned()).collect();
        if !self.env.contains_key(&format!("{prefix}__code_epoch")) {
            return;
        }
        let sorts: Vec<String> = world.iter().map(|v| v.ty.sort()).collect();
        // The sorts name the function, so one contract's world has one function. A struct's sort is
        // a quoted symbol, whose bars can't appear inside the quoted name.
        let wfun = format!("|sv_world {}|", sorts.join(" ").replace('|', ""));
        if self.declared_funs.insert(wfun.clone()) {
            self.smt.send(&format!("(declare-fun {wfun} ({}) Int)\n", sorts.join(" ")));
        }
        let w = if world.is_empty() {
            "0".to_string()
        } else {
            format!("({wfun} {})", world.iter().map(|v| v.t.as_str()).collect::<Vec<_>>().join(" "))
        };
        let mut asorts = vec![target.ty.sort()];
        asorts.extend(args.iter().map(|a| a.ty.sort()));
        asorts.push("Int".into());
        let mut avs = vec![target.t.clone()];
        avs.extend(args.iter().map(|a| a.t.clone()));
        avs.push(w);
        for (i, o) in out.iter_mut().enumerate() {
            let f = format!("|sv_view {cn}.{m}/{} {i}|", args.len());
            if self.declared_funs.insert(format!("{f}:{}", asorts.join(","))) {
                self.smt.send(&format!(
                    "(declare-fun {f} ({}) {})\n",
                    asorts.join(" "),
                    o.ty.sort()
                ));
            }
            let term = format!("({f} {})", avs.join(" "));
            self.smt.send(&format!("(assert (= {} {term}))\n", o.t));
        }
    }

    /// The declared named type of an expression, where it is visible syntactically: a call
    /// whose target declares a named return type (`slot.asBoolean()`, `f(x)`) or `T.wrap(x)`.
    /// User-defined value types share their underlying type in `Ty`, so this is what tells
    /// overloads such as TransientSlot's `tload(BooleanSlot)` and `tload(Int256Slot)` apart.
    fn nominal(&self, e: &'a Expr<'a>) -> Option<String> {
        let ExprKind::Call(callee, args) = &e.peel_parens().kind else {
            return None;
        };
        match &callee.peel_parens().kind {
            ExprKind::Member(b, m) => {
                let m = m.as_str();
                if let ExprKind::Member(b2, un) = &b.peel_parens().kind
                    && let ExprKind::Ident(owner) = &b2.peel_parens().kind
                    && m == "wrap"
                    && self
                        .prog
                        .resolve_udvt(Some(self.c), Some(owner.as_str()), un.as_str())
                        .is_some()
                {
                    return Some(un.as_str().to_string());
                }
                if let ExprKind::Ident(bn) = &b.peel_parens().kind
                    && m == "wrap"
                    && self.prog.resolve_udvt(Some(self.c), None, bn.as_str()).is_some()
                {
                    return Some(bn.as_str().to_string());
                }
                let n = args.exprs().count();
                let cands = self.prog.using_fns(m, n);
                let want = self.nominal(b);
                let f = cands
                    .iter()
                    .find(|(_, f)| {
                        want.is_some()
                            && f.item.header.parameters.first().and_then(|p| decl_type_name(&p.ty))
                                == want
                    })
                    .or(cands.first())?
                    .1;
                f.item.header.returns().first().and_then(|p| decl_type_name(&p.ty))
            }
            ExprKind::Ident(n) => {
                let f = self.c.funcs.iter().find(|f| f.name == n.as_str())?;
                f.item.header.returns().first().and_then(|p| decl_type_name(&p.ty))
            }
            _ => None,
        }
    }

    /// Resolve `base.m(argv)` to a `using L for T` library function: by the receiver's declared
    /// named type when it is known, otherwise by argument types.
    #[allow(clippy::type_complexity)]
    fn pick_using(
        &mut self,
        base: &'a Expr<'a>,
        m: &str,
        argv: &[&'a Expr<'a>],
    ) -> R<Option<(&'p Contract<'a>, &'p Func<'a>, Vec<Val>, Vec<&'a Expr<'a>>)>> {
        let cands = self.prog.using_fns(m, argv.len());
        if cands.is_empty() {
            return Ok(None);
        }
        // A member of the receiver's contract type is that member (an attached library
        // function of the same name would make the call ambiguous, which solc rejects), never a
        // library function that happens to share its name.
        let receiver = match &base.peel_parens().kind {
            ExprKind::Ident(i) => match self.env.get(i.as_str()).map(|v| &v.ty) {
                Some(Ty::Contract(n)) => Some(n.clone()),
                _ => None,
            },
            _ => None,
        };
        if let Some(n) = receiver.or_else(|| self.nominal(base))
            && self.prog.contract(&n).is_some_and(|c| {
                c.kind != ast::ContractKind::Library && c.funcs.iter().any(|g| g.name == m)
            })
        {
            return Ok(None);
        }
        let mut all: Vec<&'a Expr<'a>> = vec![base];
        all.extend(argv.iter().copied());
        let vals = all.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
        let (lib, f) = if cands.len() == 1 {
            cands[0]
        } else {
            let want = self.nominal(base);
            let named = want.as_ref().and_then(|w| {
                cands.iter().copied().find(|(_, f)| {
                    f.item.header.parameters.first().and_then(|p| decl_type_name(&p.ty)).as_ref()
                        == Some(w)
                })
            });
            match named {
                Some(x) => x,
                None => {
                    let fs: Vec<&'p Func<'a>> = cands.iter().map(|(_, f)| *f).collect();
                    let f = pick_in(fs, &vals).unwrap_or(cands[0].1);
                    *cands.iter().find(|(_, g)| std::ptr::eq(*g, f)).unwrap()
                }
            }
        };
        if std::env::var_os("SOLAR_VERIFY_DEBUG").is_some() {
            eprintln!(
                "using {m}: {} candidates, receiver {:?}, picked {}({:?})",
                cands.len(),
                self.nominal(base),
                f.name,
                f.item.header.parameters.first().and_then(|p| decl_type_name(&p.ty))
            );
        }
        Ok(Some((lib, f, vals, all)))
    }

    fn internal_call(
        &mut self,
        c: &'p Contract<'a>,
        f: &'p Func<'a>,
        args: Vec<Val>,
        span: Span,
        library: bool,
    ) -> R<Vec<Val>> {
        // Any call into a library while verifying a non-library host runs in the host's frame,
        // including unqualified sibling calls inside an inlined library function.
        let library = library
            || (c.kind == ast::ContractKind::Library
                && self.host.kind != ast::ContractKind::Library);
        // A recursive call of a function with a termination measure, made from its own body:
        // the measure is >= 0 here and smaller at the call's arguments.
        let mut measured = false;
        if !self.spec
            && let Some(dec) = &f.decreases
            && f.spec_body.is_none()
        {
            let key = (f.contract.clone(), f.name.clone());
            let inside = match self.unfolding.last() {
                Some(k) => *k == key,
                None => self.cur_fn.as_ref() == Some(&key),
            };
            if inside {
                measured = true;
                let d0 = self.eval_spec(dec.expr)?.t;
                let mut saved = vec![];
                for ((n, ty), a) in f.params.iter().zip(&args) {
                    let v = Var {
                        ty: ty.clone(),
                        t: Self::coerce(ty, a.clone()).t,
                        len: a.len.clone(),
                    };
                    saved.push((n.clone(), self.env.insert(n.clone(), v)));
                }
                let d1 = self.eval_spec(dec.expr);
                for (n, old) in saved {
                    match old {
                        Some(v) => self.env.insert(n, v),
                        None => self.env.remove(&n),
                    };
                }
                let d1 = d1?.t;
                self.check(
                    &format!("(and (<= 0 {d0}) (< {d1} {d0}))"),
                    &format!("the decreases measure of recursive `{}` must stay >= 0 and decrease at each recursive call", f.name),
                    span,
                    Some(dec),
                );
            }
        }
        if self.spec && f.opaque && self.reveal.as_deref() != Some(f.name.as_str()) {
            let ret = f
                .rets
                .first()
                .map(|r| r.1.clone())
                .ok_or((span, format!("opaque `{}` needs one return value", f.name)))?;
            let fname = format!("|op.{}.{}/{}|", c.name, f.name, f.params.len());
            if self.declared_funs.insert(fname.clone()) {
                let a: Vec<String> = f.params.iter().map(|p| p.1.sort()).collect();
                self.smt.send(&format!(
                    "(declare-fun {fname} ({}) {})
",
                    a.join(" "),
                    ret.sort()
                ));
                if !f.unbounded {
                    self.ret_bound(&fname, &ret);
                }
            }
            let t = if args.is_empty() {
                fname
            } else {
                format!(
                    "({fname} {})",
                    args.iter().map(|a| a.t.clone()).collect::<Vec<_>>().join(" ")
                )
            };
            if self.bound.is_empty()
                && !f.unbounded
                && let Some(r) = ret.range(&t)
            {
                self.smt.send(&format!(
                    "(assert {r})
"
                ));
            }
            // an unbounded application is a mathematical integer, of no machine type
            let ret = if f.unbounded && ret.sort() == "Int" { Ty::Lit } else { ret };
            return Ok(vec![Self::val(ret, t)]);
        }
        if self.spec && f.opaque {
            // revealing this application: unfold once, nested uses stay opaque
            self.reveal = None;
        }
        if self.spec {
            let Some(body) = f.spec_body else {
                // A pure function is deterministic, so in specs it can stand for an uninterpreted
                // function of its arguments (equal inputs, equal outputs; nothing else is known).
                let pure = matches!(f.item.header.state_mutability(), ast::StateMutability::Pure);
                let ret = f.rets.first().map(|r| r.1.clone());
                let scalar = |t: &Ty| t.sort() == "Int" || t.sort() == "Bool";
                if pure
                    && f.rets.len() == 1
                    && f.params.iter().all(|p| scalar(&p.1))
                    && ret.as_ref().is_some_and(scalar)
                {
                    let ret = ret.unwrap();
                    let sig: Vec<String> = f.params.iter().map(|p| p.1.name()).collect();
                    let fname = format!("|fn.{}.{}({})|", c.name, f.name, sig.join(","));
                    let key = format!("{fname}/{}", args.len());
                    if self.declared_funs.insert(key) {
                        let a: Vec<String> = f.params.iter().map(|p| p.1.sort()).collect();
                        self.smt.send(&format!(
                            "(declare-fun {fname} ({}) {})\n",
                            a.join(" "),
                            ret.sort()
                        ));
                        self.ret_bound(&fname, &ret);
                        let ax = self.pure_contract_axiom(c, f, &fname)?;
                        self.pure_axioms.insert(fname.clone(), ax);
                    }
                    let t = if args.is_empty() {
                        fname.clone()
                    } else {
                        format!(
                            "({fname} {})",
                            args.iter().map(|a| a.t.clone()).collect::<Vec<_>>().join(" ")
                        )
                    };
                    // its contract, at these arguments (quantifier-free), or for all arguments
                    // where they mention a quantifier's variables
                    if let Some(Some((syms, body))) = self.pure_axioms.get(&fname) {
                        let fact = if self.bound.is_empty() {
                            let to: Vec<String> = args.iter().map(|a| a.t.clone()).collect();
                            Some(ground::subst_atoms(body, syms, &to).to_string())
                        } else if self.declared_funs.insert(format!("{fname}/contract")) {
                            let decls: Vec<String> = syms
                                .iter()
                                .zip(&f.params)
                                .map(|(s, p)| format!("({s} {})", p.1.sort()))
                                .collect();
                            Some(if syms.is_empty() {
                                body.to_string()
                            } else {
                                format!(
                                    "(forall ({}) (! {body} :pattern (({fname} {}))))",
                                    decls.join(" "),
                                    syms.join(" ")
                                )
                            })
                        } else {
                            None
                        };
                        if let Some(fact) = fact {
                            self.smt.send(&format!("(assert {fact})\n"));
                        }
                    }
                    if self.bound.is_empty()
                        && let Some(r) = ret.range(&t)
                    {
                        self.smt.send(&format!("(assert {r})\n"));
                    }
                    return Ok(vec![Self::val(ret, t)]);
                }
                return self.spec_inline(c, f, &args, span);
            };
            let saved = self.env.clone();
            for ((n, ty), a) in f.params.iter().zip(&args) {
                self.env
                    .insert(n.clone(), Var { ty: ty.clone(), t: a.t.clone(), len: a.len.clone() });
            }
            // the body's names are the callee's: its contract's functions and constants
            let saved_c = std::mem::replace(&mut self.c, c);
            let r = self.eval(body);
            self.c = saved_c;
            self.env = saved;
            let mut v = r?;
            if let Some((_, ty)) = f.rets.first() {
                v.ty = ty.clone();
            }
            return Ok(vec![v]);
        }
        let saved_env = std::mem::take(&mut self.env);
        let saved_aliases = std::mem::take(&mut self.aliases);
        let saved_slocals = std::mem::take(&mut self.slocals);
        let saved_alias_env = std::mem::take(&mut self.alias_env);
        let saved_alias_owner = std::mem::take(&mut self.alias_owner);
        let saved_raw_enums = std::mem::take(&mut self.raw_enums);
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, c);
        let host_state = &self.host.state;
        for (k, v) in &saved_env {
            if k.contains('.') || k == "this" || (!library && c.state.iter().any(|s| &s.name == k))
            {
                self.env.insert(k.clone(), v.clone());
            } else if library
                && host_state.iter().any(|s| &s.name == k)
                && !saved_env.contains_key(&format!("@host.{k}"))
            {
                // the host contract's state stays live, out of reach of the library's names
                self.env.insert(format!("@host.{k}"), v.clone());
            }
        }
        // a library's call ghosts are its caller's: the library runs in the caller's frame
        if library {
            for k in crate::prog::CALL_GHOSTS {
                if let Some(sv) = c.state.iter().find(|s| s.name == k) {
                    let v = self
                        .env
                        .get(&format!("@host.{k}"))
                        .cloned()
                        .unwrap_or_else(|| self.fresh_var(k, &sv.ty));
                    self.env.insert(k.to_string(), v);
                }
            }
        }
        for ((n, ty), a) in f.params.iter().zip(&args) {
            let a = Self::coerce(ty, a.clone());
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
        }
        let result = (|| -> R<Vec<Val>> {
            // A `public` function's contract was proved under its external-entry assumptions
            // (`msg.value == 0` when non-payable; `address(this).balance >= msg.value` when
            // payable). An internal call from a payable or standalone internal caller skips the
            // external dispatcher, so inline the body when possible instead of assuming those
            // external-entry facts; otherwise check them at the call site.
            let inline_public = f.is_entry()
                && !library
                && !self.non_payable_entry
                && !f.trusted
                && !f.opaque
                && f.decreases.is_none()
                && f.item.body.is_some()
                && self.depth < 8
                && !self.reaches_current(f)
                && !self.unfolding.iter().any(|(cn, nm)| cn == &f.contract && nm == &f.name);
            if f.has_contract() && !inline_public {
                for r in &f.requires {
                    let v = self.eval_spec(r.expr)?;
                    self.check(
                        &v.t,
                        &format!("precondition of `{}` not satisfied", f.name),
                        span,
                        Some(r),
                    );
                }
                // an entry point's contract was proved from a state satisfying the contract
                // invariants: an internal call of it owes them too
                if f.is_entry() && !library {
                    let c = self.c;
                    let mut items = vec![];
                    for inv in &c.invariants {
                        items.push((self.eval_spec(inv.expr)?.t, inv));
                    }
                    let kind = format!(
                        "contract invariant must hold at an internal call of entry point `{}` (its contract assumes it)",
                        f.name
                    );
                    self.check_invs(items, &kind, span);
                    if !self.non_payable_entry {
                        if f.item.header.state_mutability() == ast::StateMutability::Payable {
                            if let (Some(bal), Some(this), Some(val)) = (
                                self.env.get("__balance").cloned(),
                                self.env.get("this").cloned(),
                                self.env.get("msg.value").cloned(),
                            ) {
                                self.check(
                                    &format!("(>= (select {} {}) {})", bal.t, this.t, val.t),
                                    &format!(
                                        "address(this).balance must be at least msg.value at an internal call of payable public function `{}` (its contract assumes external value credit)",
                                        f.name
                                    ),
                                    span,
                                    None,
                                );
                            }
                        } else if let Some(val) = self.env.get("msg.value").cloned() {
                            self.check(
                                &format!("(= {} 0)", val.t),
                                &format!(
                                    "msg.value must be 0 at an internal call of non-payable public function `{}` (its contract assumes the external callvalue check)",
                                    f.name
                                ),
                                span,
                                None,
                            );
                        }
                    }
                }
                // Its body is not executed here, so whether it reverts is known only through
                // its succeeds-if: without one, the call may revert. A callee that can call back
                // into the function being proved would make that proof rest on itself (and the
                // recursion need not end), so such a call may revert too.
                // A recursive call whose measure is proved to decrease (`measured`) may take
                // the callee's succeeds-if: by induction on the measure, it holds there.
                if f.succeeds.is_empty() || (self.reaches_current(f) && !measured) {
                    self.reverts_if("true");
                } else {
                    let mut ps = vec![];
                    for sp in &f.succeeds {
                        ps.push(self.eval_spec(sp.expr)?.t);
                    }
                    let p = if ps.len() == 1 {
                        ps.pop().unwrap()
                    } else {
                        format!("(and {})", ps.join(" "))
                    };
                    self.reverts_if(&format!("(not {p})"));
                }
                // its runtime checks: the call reverts unless they hold, and then they are facts
                for ck in &f.checks {
                    self.runtime_check(ck)?;
                }
                if library
                    && !f.trusted
                    && self.calls_out(c, f.item, &mut FxHashSet::default())
                    && !self.cur_fn.as_ref().is_some_and(|(_, n)| n == "constructor")
                    && !self.host.invariants.is_empty()
                {
                    let kind = if f.is_static() {
                        "contract invariant must hold before a static external call (read-only reentrancy)"
                    } else {
                        "contract invariant must hold before an external call (reentrancy)"
                    };
                    self.with_host(|s| -> R<()> {
                        let hc = s.c;
                        let mut items = vec![];
                        for inv in &hc.invariants {
                            items.push((s.eval_spec(inv.expr)?.t, inv));
                        }
                        s.check_invs(items, kind, span);
                        Ok(())
                    })?;
                }
                self.old = Some(self.env.clone());
                let has_modifies = !f.modifies.is_empty();
                let under_lock = if library { None } else { self.modset_under_lock(f) };
                let keep_invs = under_lock.as_ref().and_then(|(_, own)| own.clone());
                let ms: FieldModset = under_lock
                    .map(|(ms, _)| Some(ms))
                    .unwrap_or_else(|| self.modset_paths(f, &mut FxHashSet::default()))
                    .unwrap_or_else(|| {
                        c.state
                            .iter()
                            .filter(|s| !s.constant && !s.immutable)
                            .map(|s| (s.name.clone(), None))
                            .collect()
                    });
                for (n, flds) in ms {
                    if has_modifies && !is_builtin_state(&n) {
                        continue;
                    }
                    if c.state.iter().any(|s| s.name == n) {
                        self.havoc_var(&n, &n, flds.as_ref());
                        if library && crate::prog::CALL_GHOSTS.contains(&n.as_str()) {
                            let hk = format!("@host.{n}");
                            if self.env.contains_key(&hk)
                                && let Some(v) = self.env.get(&n).cloned()
                            {
                                self.env.insert(hk, v);
                            }
                        }
                    } else if self.env.contains_key(&format!("@host.{n}")) {
                        // raw/transient storage a library writes with sstore/tstore
                        self.havoc_var(&format!("@host.{n}"), &n, flds.as_ref());
                    }
                }
                if has_modifies {
                    self.apply_modifies(f)?;
                }
                if let Some(own) = keep_invs {
                    let c = self.c;
                    for inv in &c.invariants {
                        if self.spec_state_names(inv.expr).iter().all(|n| !own.contains(n)) {
                            let v = self.eval_spec(inv.expr)?;
                            self.assume(&v.t);
                        }
                    }
                }
                // A library function runs in this frame: the calls it makes count in this frame's
                // call counters, whatever else it is trusted not to touch (a view or pure one
                // only STATICCALLs).
                if library && self.calls_out(c, f.item, &mut FxHashSet::default()) {
                    for k in crate::prog::CALL_GHOSTS {
                        if f.is_static() && k != "__staticcalls" && k != "__selector_calls" {
                            continue;
                        }
                        let hk = format!("@host.{k}");
                        if let Some(hv) = self.env.get(&hk).cloned() {
                            let v = self.fresh_var(k, &hv.ty);
                            if c.state.iter().any(|s| s.name == k) {
                                self.env.insert(k.to_string(), v.clone());
                            }
                            self.env.insert(hk, v);
                        }
                    }
                }
                if library && !f.trusted && self.modset(f, &mut FxHashSet::default()).is_none() {
                    // a library function that may call out: everything of the caller may change
                    // (a @custom:trusted library function is trusted not to reenter: like a
                    // summary, it touches the caller only through its storage parameters)
                    let keys: Vec<(String, Ty)> = self
                        .env
                        .iter()
                        .filter(|(k, _)| {
                            k.starts_with("@host.")
                                && *k != "@host.__time"
                                && !self.host.frame_ghosts.iter().any(|g| k[6..] == *g)
                                && !self
                                    .host
                                    .state
                                    .iter()
                                    .any(|s| (s.immutable || s.constant) && k[6..] == s.name)
                        })
                        .map(|(k, v)| (k.clone(), v.ty.clone()))
                        .collect();
                    // Where its own writes (external calls aside) miss the state of the host's
                    // call-stable relations, only reentrant entry points change that state, and
                    // each keeps them.
                    let stable = !self.host.call_stable.is_empty() && {
                        self.lock_modset.set(true);
                        let own = self.modset(f, &mut FxHashSet::default());
                        self.lock_modset.set(false);
                        own.is_some_and(|own| {
                            let host = self.host;
                            host.call_stable.iter().all(|r| {
                                // a spec function R calls may read any state: then no own
                                // write at all
                                let mut calls = false;
                                walk::sub_exprs(r.expr, &mut |x| {
                                    calls |= matches!(x.kind, ExprKind::Call(..))
                                });
                                if calls {
                                    own.is_empty()
                                } else {
                                    self.spec_state_names(r.expr).iter().all(|n| !own.contains(n))
                                }
                            })
                        })
                    };
                    let pre = stable.then(|| self.with_host(|s| s.env.clone()));
                    for (k, ty) in keys {
                        let v = self.fresh_var(&k[6..], &ty);
                        self.env.insert(k, v);
                    }
                    if let Some(pre) = pre {
                        self.with_host(|s| s.assume_call_stable(pre))?;
                    }
                }
                if !f.is_static() && !has_modifies {
                    for (i, p) in f.item.header.parameters.iter().enumerate() {
                        if p.data_location == Some(ast::DataLocation::Storage) {
                            let (n, ty) = &f.params[i];
                            let v = self.fresh_var(n, ty);
                            self.env.insert(n.clone(), v);
                        }
                    }
                }
                // memory reference parameters the body may write: the caller's object takes the
                // callee's final value, known only through the ensures (old(p) is the value
                // before the call)
                for (i, p) in f.item.header.parameters.iter().enumerate() {
                    let (n, ty) = &f.params[i];
                    if Self::mem_ref_param(p, ty) && self.mem_param_written(f, n) {
                        let v = self.fresh_var(n, ty);
                        self.env.insert(n.clone(), v);
                    }
                }
                for (n, ty) in &f.rets {
                    let v = self.fresh_var(n, ty);
                    self.env.insert(n.clone(), v);
                }
                let saved_rets = std::mem::replace(
                    &mut self.rets,
                    f.rets.iter().map(|(n, _)| n.clone()).collect(),
                );
                for en in &f.ensures {
                    let v = self.eval_spec(en.expr);
                    if v.is_err() {
                        self.rets = saved_rets.clone();
                    }
                    let v = v?;
                    self.assume(&v.t);
                }
                self.rets = saved_rets;
            } else if self.unfoldings(f) >= 2 {
                // Recursion without a contract is unfolded twice; a third nested call must be
                // unreachable, so the path ends here once that is proved.
                self.check(
                    "false",
                    &format!(
                        "a third nested call of recursive `{}` may be reached; recursion without @custom:requires/ensures is unfolded twice, so it is not modelled",
                        f.name
                    ),
                    span,
                    None,
                );
                self.assume("false");
                for (n, ty) in &f.rets {
                    let z = self.zero_var(ty);
                    self.env.insert(n.clone(), z);
                }
            } else {
                if self.depth > 8 {
                    return Err((
                        span,
                        format!("recursive call to `{}` needs @custom:requires/ensures", f.name),
                    ));
                }
                self.depth += 1;
                self.unfolding.push((f.contract.clone(), f.name.clone()));
                self.old = Some(self.env.clone());
                for (n, ty) in &f.rets {
                    let z = self.zero_var(ty);
                    self.env.insert(n.clone(), z);
                }
                for (p, (n, ty)) in f.item.header.returns().iter().zip(&f.rets) {
                    if p.data_location == Some(ast::DataLocation::Storage) {
                        self.slocals.insert(n.clone(), ty.clone());
                    }
                }
                self.frames.push(Frame { rets: f.rets.clone(), exits: vec![] });
                let saved_ph = std::mem::take(&mut self.ph);
                let saved_loops = std::mem::take(&mut self.loops);
                // An unchecked block covers only its own statements, not the functions it calls.
                let saved_unchecked = std::mem::replace(&mut self.unchecked, false);
                let r = self.exec_fn_body(f, 0);
                self.unchecked = saved_unchecked;
                self.ph = saved_ph;
                self.loops = saved_loops;
                let fr = self.frames.pop().unwrap();
                self.unfolding.pop();
                self.depth -= 1;
                r?;
                let mut st = fr.exits;
                st.push((self.guard.clone(), self.env.clone()));
                let (g, e) = self.merge(st);
                self.guard = g;
                self.env = e;
            }
            let mut out: Vec<Val> = vec![];
            let mut ra = None;
            for (p, (n, _)) in f.item.header.returns().iter().zip(&f.rets) {
                if p.data_location != Some(ast::DataLocation::Storage) {
                    continue;
                }
                if let Some(t) = self.aliases.get(n).copied() {
                    // capture the callee's own names the location is built from
                    let mut cap = self.alias_env.get(n).cloned().unwrap_or_default();
                    let mut ids = vec![];
                    walk::sub_exprs(t, &mut |x| {
                        if let ExprKind::Ident(i) = &x.kind {
                            ids.push(i.as_str().to_string());
                        }
                    });
                    let mut ok = true;
                    for i in ids {
                        if cap.contains_key(&i)
                            || c.state.iter().any(|s| s.name == i)
                            || self.host.state.iter().any(|s| s.slot.is_some() && s.name == i)
                        {
                            continue;
                        }
                        if self.aliases.contains_key(&i) {
                            ok = false;
                        } else if let Some(v) = self.env.get(&i) {
                            cap.insert(i, v.clone());
                        }
                    }
                    let roots = self.lval_roots(t, c, &mut FxHashSet::default());
                    let host_slot = !roots.is_empty()
                        && roots.iter().all(|r| {
                            self.host.state.iter().any(|s| s.slot.is_some() && s.name == *r)
                        });
                    if ok && (!library || host_slot) {
                        let owner = self.alias_owner.get(n).copied().or(if library {
                            Some(c)
                        } else {
                            None
                        });
                        ra = Some((t, cap, owner));
                    }
                }
                break;
            }
            for (n, _) in &f.rets {
                self.check_raw_enum(n, span)?;
            }
            for (n, _) in &f.rets {
                match self.aliases.get(n).copied() {
                    // a storage return variable pointed somewhere: its current value
                    Some(_) => out.push(self.with_alias(n, |s, t| s.eval(t))?),
                    None => out.push(
                        self.env
                            .get(n)
                            .cloned()
                            .ok_or((span, format!("return value `{n}` is unset")))?,
                    ),
                }
            }
            // Set after `self.eval(t)` above: evaluating `t` may itself call a
            // storage-returning helper and overwrite `ret_alias_out`.
            self.ret_alias_out = ra;
            for (i, p) in f.item.header.parameters.iter().enumerate() {
                if Self::writes_back(p, &f.params[i].1) {
                    out.push(self.env[&f.params[i].0].clone());
                }
            }
            Ok(out)
        })();
        let callee_env = std::mem::replace(&mut self.env, saved_env);
        self.raw_enums = saved_raw_enums;
        self.aliases = saved_aliases;
        self.slocals = saved_slocals;
        self.alias_env = saved_alias_env;
        self.alias_owner = saved_alias_owner;
        self.old = saved_old;
        self.c = saved_c;
        let mut rets = result?;
        self.ret_alias = self.ret_alias_out.take();
        self.storage_param_out = rets.split_off(f.rets.len());
        // A deterministic pure function's result is its spec-level application: specs and loop
        // invariants that name f(args) see what this call returned (on the paths it returned).
        if !self.spec
            && rets.len() == 1
            && let Some(uf) = self.pure_app(c, f, &args)
        {
            self.assume(&format!("(= {} {uf})", rets[0].t));
        } else if !self.spec
            && rets.len() == 1
            && let Some(uf) = self.det_app(c, f, &args)
        {
            self.assume(&format!("(= {} {uf})", rets[0].t));
        }
        let caller_lib = self.in_library();
        for (k, v) in callee_env {
            if !caller_lib
                && let Some(n) = k.strip_prefix("@host.")
                && self.env.contains_key(n)
            {
                self.env.insert(n.to_string(), v);
            } else if self.env.contains_key(&k)
                && (k.contains('.') || (!library && c.state.iter().any(|s| s.name == k)))
            {
                if caller_lib
                    && let Some(cn) = k.strip_prefix("@host.")
                    && crate::prog::CALL_GHOSTS.contains(&cn)
                    && self.env.contains_key(cn)
                {
                    self.env.insert(cn.to_string(), v.clone());
                }
                self.env.insert(k, v);
            }
        }
        Ok(rets)
    }

    /// The spec-level application `|fn.C.f(T..)|(args)` of a deterministic pure function with
    /// scalar parameters and one scalar result (what specs see of a pure function without a
    /// single `return`), declared on first use.
    fn pure_app(&mut self, c: &'p Contract<'a>, f: &'p Func<'a>, args: &[Val]) -> Option<String> {
        let scalar = |t: &Ty| t.sort() == "Int" || t.sort() == "Bool";
        if f.spec_body.is_some()
            || f.opaque
            || f.rets.len() != 1
            || !scalar(&f.rets[0].1)
            || !f.params.iter().all(|p| scalar(&p.1))
            || args.len() != f.params.len()
            || !self.deterministic(f, &mut FxHashSet::default())
        {
            return None;
        }
        let ret = f.rets[0].1.clone();
        let sig: Vec<String> = f.params.iter().map(|p| p.1.name()).collect();
        let fname = format!("|fn.{}.{}({})|", c.name, f.name, sig.join(","));
        if self.declared_funs.insert(format!("{fname}/{}", args.len())) {
            let a: Vec<String> = f.params.iter().map(|p| p.1.sort()).collect();
            self.smt.send(&format!(
                "(declare-fun {fname} ({}) {})
",
                a.join(" "),
                ret.sort()
            ));
            self.ret_bound(&fname, &ret);
        }
        Some(if args.is_empty() {
            fname
        } else {
            let ts: Vec<String> = f
                .params
                .iter()
                .zip(args)
                .map(|((_, ty), a)| Self::coerce(ty, a.clone()).t)
                .collect();
            format!("({fname} {})", ts.join(" "))
        })
    }

    /// For a deterministic pure function with one scalar result and reference parameters
    /// (memory structs and arrays whose values hold all they contain), an uninterpreted function
    /// of the parameter values (and the lengths of dynamic arrays): two calls with equal
    /// arguments return the same value. Specs do not name it (`pure_app` covers scalar ones).
    fn det_app(&mut self, c: &'p Contract<'a>, f: &'p Func<'a>, args: &[Val]) -> Option<String> {
        if f.spec_body.is_some()
            || f.opaque
            || f.rets.len() != 1
            || !matches!(f.rets[0].1.sort().as_str(), "Int" | "Bool")
            || args.len() != f.params.len()
            || !f.params.iter().all(|(_, t)| self.whole_value(t, 0))
            || !self.deterministic(f, &mut FxHashSet::default())
        {
            return None;
        }
        let mut sorts = vec![];
        let mut ts = vec![];
        for ((_, ty), a) in f.params.iter().zip(args) {
            sorts.push(ty.sort());
            ts.push(Self::coerce(ty, a.clone()).t);
            if matches!(ty, Ty::Arr(_, None)) {
                sorts.push("Int".into());
                ts.push(a.len.clone()?);
            }
        }
        let ret = f.rets[0].1.clone();
        let sig: Vec<String> = f.params.iter().map(|p| p.1.name()).collect();
        let fname = format!("|det.{}.{}({})|", c.name, f.name, sig.join(","));
        if self.declared_funs.insert(fname.clone()) {
            self.smt.send(&format!(
                "(declare-fun {fname} ({}) {})
",
                sorts.join(" "),
                ret.sort()
            ));
            self.ret_bound(&fname, &ret);
        }
        Some(format!("({fname} {})", ts.join(" ")))
    }

    /// Whether a memory value of type `t` is all in its term: scalars, structs (whose dynamic
    /// array fields carry their lengths) and arrays of such values, but not bytes, strings or
    /// function pointers (no term holds their contents) nor an array of dynamic arrays (whose
    /// inner lengths no term holds).
    fn whole_value(&self, t: &Ty, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        match t {
            Ty::Opaque | Ty::Fn(_) | Ty::Map(..) | Ty::Lit => false,
            Ty::Arr(e, _) => !matches!(**e, Ty::Arr(_, None)) && self.whole_value(e, depth + 1),
            Ty::Struct(n) => self
                .prog
                .struct_fields(n)
                .is_some_and(|fs| fs.iter().all(|(_, ft)| self.whole_value(ft, depth + 1))),
            _ => true,
        }
    }

    /// Whether `f` computes a function of its arguments alone: pure, no modifier, no external
    /// call, creation or call through a pointer, no environment read (`msg`, `block`, `tx`,
    /// `this`, `gasleft`), assembly of arithmetic only, and the same of every function it calls.
    fn deterministic(&self, f: &'p Func<'a>, seen: &mut FxHashSet<String>) -> bool {
        if !seen.insert(format!("{}.{}/{}", f.contract, f.name, f.params.len())) {
            return true;
        }
        let Some(body) = &f.item.body else { return false };
        if !matches!(f.item.header.state_mutability(), ast::StateMutability::Pure)
            || !f.item.header.modifiers.is_empty()
        {
            return false;
        }
        const ARITH: &[&str] = &[
            "add",
            "sub",
            "mul",
            "div",
            "sdiv",
            "mod",
            "smod",
            "exp",
            "not",
            "lt",
            "gt",
            "slt",
            "sgt",
            "eq",
            "iszero",
            "and",
            "or",
            "xor",
            "byte",
            "shl",
            "shr",
            "sar",
            "addmod",
            "mulmod",
            "signextend",
            "clz",
        ];
        // Assembly of arithmetic, and reads of a memory array `p` (a Solidity memory variable)
        // as a whole: its length `mload(p)` and the hash of its words
        // `keccak256(add(p, 32), mul(mload(p), 32))`. A memory variable anywhere else could read
        // its pointer, which depends on what was allocated before.
        fn asm_arith(b: &ast::yul::Block<'_>, mem: &FxHashSet<String>, ok: &mut bool) {
            use ast::yul::ExprKind as E;
            fn path(e: &ast::yul::Expr<'_>) -> Option<String> {
                match &e.kind {
                    E::Path(p) if p.segments().len() == 1 => {
                        Some(p.segments()[0].as_str().to_string())
                    }
                    _ => None,
                }
            }
            fn lit(e: &ast::yul::Expr<'_>, k: u64) -> bool {
                matches!(&e.kind, E::Lit(l) if matches!(&l.kind, LitKind::Number(n) if *n == k))
            }
            fn call<'e, 'x>(
                e: &'e ast::yul::Expr<'x>,
                name: &str,
                n: usize,
            ) -> Option<&'e [ast::yul::Expr<'x>]> {
                match &e.kind {
                    E::Call(c) if c.name.as_str() == name && c.arguments.len() == n => {
                        Some(&c.arguments[..])
                    }
                    _ => None,
                }
            }
            // mload(p) for a memory variable p
            fn len_of(e: &ast::yul::Expr<'_>, mem: &FxHashSet<String>) -> Option<String> {
                call(e, "mload", 1).and_then(|a| path(&a[0])).filter(|p| mem.contains(p))
            }
            fn words(e: &ast::yul::Expr<'_>, mem: &FxHashSet<String>) -> bool {
                let Some(a) = call(e, "keccak256", 2) else { return false };
                let Some(off) = call(&a[0], "add", 2) else { return false };
                let p = match (path(&off[0]), path(&off[1])) {
                    (Some(p), None) if lit(&off[1], 32) => p,
                    (None, Some(p)) if lit(&off[0], 32) => p,
                    _ => return false,
                };
                let n = call(&a[1], "mul", 2)
                    .and_then(|m| match (len_of(&m[0], mem), len_of(&m[1], mem)) {
                        (Some(q), None) if lit(&m[1], 32) => Some(q),
                        (None, Some(q)) if lit(&m[0], 32) => Some(q),
                        _ => None,
                    })
                    .or_else(|| {
                        call(&a[1], "shl", 2)
                            .and_then(|m| len_of(&m[1], mem).filter(|_| lit(&m[0], 5)))
                    });
                mem.contains(&p) && n.as_deref() == Some(p.as_str())
            }
            fn ex(e: &ast::yul::Expr<'_>, mem: &FxHashSet<String>, ok: &mut bool) {
                if len_of(e, mem).is_some() || words(e, mem) {
                    return;
                }
                match &e.kind {
                    E::Call(c) => {
                        *ok &= ARITH.contains(&c.name.as_str());
                        for a in c.arguments.iter() {
                            ex(a, mem, ok);
                        }
                    }
                    E::Path(p) => {
                        if p.segments().iter().any(|s| mem.contains(s.as_str())) {
                            *ok = false;
                        }
                    }
                    E::Lit(_) => {}
                }
            }
            for s in b.stmts.iter() {
                use ast::yul::StmtKind as K;
                match &s.kind {
                    K::Block(b) => asm_arith(b, mem, ok),
                    K::AssignSingle(_, e) | K::AssignMulti(_, e) | K::Expr(e) => ex(e, mem, ok),
                    K::VarDecl(_, Some(e)) => ex(e, mem, ok),
                    K::VarDecl(_, None) => {}
                    K::If(c, b) => {
                        ex(c, mem, ok);
                        asm_arith(b, mem, ok);
                    }
                    K::Switch(sw) => {
                        ex(&sw.selector, mem, ok);
                        for c in sw.cases.iter() {
                            asm_arith(&c.body, mem, ok);
                        }
                    }
                    _ => *ok = false,
                }
            }
        }
        let mut ok = true;
        let mut callees: Vec<&'p Func<'a>> = vec![];
        let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
        let owner = self.prog.contract(&f.contract);
        let mut locals: FxHashSet<String> = FxHashSet::default();
        // the variables that hold memory pointers (reference-type parameters and locals)
        let mut mem: FxHashSet<String> = f
            .params
            .iter()
            .chain(&f.rets)
            .filter(|(_, t)| !matches!(t.sort().as_str(), "Int" | "Bool"))
            .map(|(n, _)| n.clone())
            .collect();
        let reference = |v: &ast::VariableDefinition<'_>| {
            v.data_location.is_some()
                || matches!(
                    v.ty.kind,
                    ast::TypeKind::Array(_) | ast::TypeKind::Custom(_) | ast::TypeKind::Mapping(_)
                )
        };
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => {
                    if let Some(n) = v.name {
                        locals.insert(n.as_str().to_string());
                        if reference(v) {
                            mem.insert(n.as_str().to_string());
                        }
                    }
                }
                StmtKind::DeclMulti(vs, _) => {
                    for v in vs.iter().filter_map(|v| v.as_ref().unspan()) {
                        if let Some(n) = v.name {
                            locals.insert(n.as_str().to_string());
                            if reference(v) {
                                mem.insert(n.as_str().to_string());
                            }
                        }
                    }
                }
                _ => {}
            });
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::Assembly(a) => asm_arith(&a.block, &mem, &mut ok),
                    StmtKind::Try(_) | StmtKind::Emit(..) => ok = false,
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Ident(i)
                            if matches!(
                                i.as_str(),
                                "msg" | "block" | "tx" | "this" | "gasleft"
                            ) =>
                        {
                            ok = false
                        }
                        // a new memory array or bytes is fresh memory; a contract creation
                        // runs outside code
                        ExprKind::New(t) if matches!(t.kind, ast::TypeKind::Custom(_)) => {
                            ok = false
                        }
                        ExprKind::New(_) => {}
                        ExprKind::Call(callee, args) => {
                            let n = args.len();
                            match &callee.peel_parens().kind {
                                ExprKind::Ident(i) => {
                                    let named: Vec<&'p Func<'a>> = owner
                                        .map(|c| &c.funcs[..])
                                        .unwrap_or(&[])
                                        .iter()
                                        .chain(free)
                                        .filter(|g| g.name == i.as_str() && g.params.len() == n)
                                        .collect();
                                    // with no function of that name, a call through a variable
                                    // (a function pointer) is not deterministic; an error,
                                    // event or conversion is
                                    let n = i.as_str();
                                    let variable = f.params.iter().any(|(p, _)| p == n)
                                        || owner
                                            .is_some_and(|c| c.state.iter().any(|s| s.name == n))
                                        || locals.contains(n);
                                    if named.is_empty() && !self.names_no_pointer(n) && variable {
                                        ok = false;
                                    }
                                    callees.extend(named);
                                }
                                ExprKind::Member(b, m) => {
                                    let lib = match &b.peel_parens().kind {
                                        ExprKind::Ident(l) => self
                                            .prog
                                            .contract(l.as_str())
                                            .filter(|c| c.kind == ast::ContractKind::Library),
                                        _ => None,
                                    };
                                    let abi = matches!(&b.peel_parens().kind, ExprKind::Ident(l) if l.as_str() == "abi");
                                    let udvt = (matches!(&b.peel_parens().kind, ExprKind::Ident(l)
                                        if self.prog.resolve_udvt(Some(self.c), None, l.as_str()).is_some())
                                        || matches!(&b.peel_parens().kind, ExprKind::Member(b2, un)
                                            if matches!(&b2.peel_parens().kind, ExprKind::Ident(o)
                                                if self.prog.resolve_udvt(Some(self.c), Some(o.as_str()), un.as_str()).is_some())))
                                        && matches!(m.as_str(), "wrap" | "unwrap");
                                    if let Some(lib) = lib {
                                        callees.extend(lib.funcs.iter().filter(|g| {
                                            g.name == m.as_str() && g.params.len() == n
                                        }));
                                    } else if !abi && !udvt {
                                        let using = self.prog.using_fns(m.as_str(), n);
                                        if using.is_empty() {
                                            ok = false;
                                        }
                                        callees.extend(using.into_iter().map(|(_, g)| g));
                                    }
                                }
                                ExprKind::Type(_) | ExprKind::New(_) => {}
                                _ => ok = false,
                            }
                        }
                        _ => {}
                    })
                });
            });
        }
        ok && callees.into_iter().all(|g| self.deterministic(g, seen))
    }

    /// The length of untracked bytes t: a function of the value, as .length reads it.
    fn opaque_len(&mut self, t: &str) -> String {
        self.declare_fun("sv_blen", 1, "Int");
        let l = format!("(sv_blen {t})");
        if self.bound.is_empty() {
            self.smt.send(&format!("(assert {})\n", Ty::Uint(256).range(&l).unwrap()));
        }
        l
    }

    /// The 32 bytes of untracked bytes `b` from byte `off` on, as a `bytes32`, the bytes past
    /// the end of `b` read as zero: what `calldataload` reads of calldata, and what a conversion
    /// to `bytesN` keeps the leading bytes of. A function of the bytes and the offset, so two
    /// evaluations (in code and in a spec) agree, and nothing else is known of it.
    fn bytes_word(&mut self, b: &str, off: &str) -> String {
        self.declare_fun("sv_bword", 2, "Int");
        self.ret_bound("sv_bword", &Ty::Bytes(256));
        let w = format!("(sv_bword {b} {off})");
        if self.bound.is_empty() && self.declared_funs.insert(format!("{w}/range")) {
            self.smt.send(&format!("(assert {})\n", Ty::Bytes(256).range(&w).unwrap()));
        }
        self.link_msg_sig();
        w
    }

    /// `msg.sig` is the first four bytes of the calldata: the EVM has no selector of its own,
    /// and Solidity reads `msg.sig` as `calldataload(0) >> 224`, which pads calldata shorter than
    /// four bytes with zeros on the right exactly as `bytes4(msg.data)` does. So the equation
    /// holds in every call, whatever its entry point (a function, `fallback`, `receive`) and
    /// however short its calldata. Stated once per function, when a word of some bytes is first
    /// read, about the calldata of the call being verified: the specs of an interface function
    /// are evaluated without one, since the callee's calldata is another.
    fn link_msg_sig(&mut self) {
        let (Some(sig), Some(data)) = (self.env.get("msg.sig"), self.env.get("msg.data")) else {
            return;
        };
        let fact =
            format!("(assert (= {} (div (sv_bword {} 0) {})))\n", sig.t, data.t, num(&pow2(224)));
        if self.declared_funs.insert("msg.sig/calldata".into()) {
            self.smt.send(&fact);
        }
    }

    /// The slice `b[lo:hi]` of untracked bytes: a function of the bytes and the bounds, so the
    /// same slice is the same value wherever it is evaluated, in code and in specs. `ok` says
    /// that the bounds are those of a slice (`0 <= lo <= hi <= b.length`), and what is known of
    /// the slice is known only there, since a spec may name a slice whose bounds do not hold:
    ///
    /// - it has `hi - lo` bytes;
    /// - its first word is that of `b` at `lo` (its byte `i` is byte `lo + i` of `b`): all of it
    ///   when the slice has 32 bytes or more, and its leading `hi - lo` bytes followed by zeros
    ///   (the padding past the slice's end) when the slice is shorter. The shorter case is stated
    ///   for a length that is a numeral only, which keeps the divisor a constant;
    /// - the slice of all of `b` is `b`.
    fn bytes_slice(&mut self, b: &str, lo: &str, hi: &str, ok: &str) -> String {
        self.declare_fun("sv_bslice", 3, "Int");
        let s = format!("(sv_bslice {b} {lo} {hi})");
        // inside a quantifier the bounds may name its variables: the slice is only a function
        if !self.bound.is_empty() || !self.declared_funs.insert(format!("{s}/facts")) {
            return s;
        }
        let (len, blen) = (self.opaque_len(&s), self.opaque_len(b));
        let (w, wb) = (self.bytes_word(&s, "0"), self.bytes_word(b, lo));
        let mut facts = format!(
            "(assert (=> {ok} (= {len} (- {hi} {lo}))))\n\
             (assert (=> (and {ok} (<= 32 (- {hi} {lo}))) (= {w} {wb})))\n\
             (assert (=> (and (= {lo} 0) (= {hi} {blen})) (= {s} {b})))\n"
        );
        if let (Ok(lo), Ok(hi)) = (lo.parse::<u64>(), hi.parse::<u64>())
            && let Some(k) = hi.checked_sub(lo).filter(|k| *k < 32)
        {
            let pad = num(&pow2(8 * (32 - k as u32)));
            facts.push_str(&format!("(assert (=> {ok} (= {w} (* (div {wb} {pad}) {pad}))))\n"));
        }
        self.smt.send(&facts);
        s
    }

    /// A memory allocation of n items of size bytes panics when the free memory pointer would
    /// pass 2^64 (it starts below 2^32, see the assembly model).
    fn alloc_limit(&mut self, n: &str, size: u32) {
        let limit = pow2(64) - pow2(32) - BigInt::from(64);
        let ok = format!("(<= (* {size} {n}) {})", num(&limit));
        self.reverts_if(&format!("(not {ok})"));
        self.assume(&ok);
    }

    /// How many unfoldings of `f` the current path is inside: the inlined calls of it on the
    /// stack, and the function being verified when it is `f` (a callee of the same name counts,
    /// as overloads may call each other).
    fn unfoldings(&self, f: &'p Func<'a>) -> usize {
        let key = (f.contract.clone(), f.name.clone());
        let on_stack = self.unfolding.iter().filter(|k| **k == key).count();
        on_stack + usize::from(self.cur_fn.as_ref() == Some(&key))
    }

    /// Whether internal function f is, or can call back into, the function being verified.
    /// Transitive internal/base/library calls are followed while external contract-instance calls
    /// (which are havocked rather than unfolded) are excluded.
    fn reaches_current(&self, f: &'p Func<'a>) -> bool {
        let Some((cc, cf)) = self.cur_fn.clone() else { return false };
        if f.contract == cc && f.name == cf {
            return true;
        }
        let owner = self.prog.contract(&f.contract).unwrap_or(self.c);
        self.calls_reach(owner, self.fn_stmts(f), &cc, &cf, &mut FxHashSet::default())
    }

    fn calls_reach(
        &self,
        owner: &'p Contract<'a>,
        stmts: Vec<&'a Stmt<'a>>,
        target_cc: &str,
        target_cf: &str,
        seen: &mut FxHashSet<(String, String)>,
    ) -> bool {
        // Each reachable internal/base/library callee candidate as (contract, fn_name).
        let mut cands: Vec<(&'p Contract<'a>, String)> = vec![];
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        let ExprKind::Call(c, _) = &x.kind else { return };
                        match &c.kind {
                            ExprKind::Ident(i) => {
                                let name = i.as_str().to_string();
                                cands.push((owner, name.clone()));
                                if let Some(free) = self.prog.contract(FREE) {
                                    cands.push((free, name));
                                }
                            }
                            ExprKind::Member(b, m) => {
                                let name = m.as_str().to_string();
                                if let ExprKind::Ident(bn) = &b.peel_parens().kind {
                                    let bn = bn.as_str();
                                    if bn == "super" {
                                        cands.push((owner, name));
                                        return;
                                    }
                                    if let Some(con) = self.prog.contract(bn)
                                        && matches!(
                                            con.kind,
                                            ast::ContractKind::Contract
                                                | ast::ContractKind::AbstractContract
                                                | ast::ContractKind::Library
                                        )
                                    {
                                        cands.push((con, name));
                                        return;
                                    }
                                }
                                // `expr.m(...)` on a value can only be an internal call via
                                // `using Lib for T`, never an unfolded contract method.
                                for lib in &self.prog.contracts {
                                    if lib.kind == ast::ContractKind::Library
                                        && lib.funcs.iter().any(|g| g.name == name)
                                    {
                                        cands.push((lib, name.clone()));
                                    }
                                }
                            }
                            _ => {}
                        }
                    })
                });
            });
        }
        for (con, name) in cands {
            for g in con.funcs.iter().chain(con.overridden.iter()).filter(|g| g.name == name) {
                if g.contract == target_cc && g.name == target_cf {
                    return true;
                }
                if !seen.insert((g.contract.clone(), g.name.clone())) {
                    continue;
                }
                let next_owner = self.prog.contract(&g.contract).unwrap_or(con);
                if self.calls_reach(next_owner, self.fn_stmts(g), target_cc, target_cf, seen) {
                    return true;
                }
            }
        }
        false
    }

    /// An implicit conversion of v to type ty: a `bytesM` widens to a wider `bytesN` by padding
    /// on the right. Every other implicit conversion keeps the value.
    /// The type two operands convert to: the wider of two integer types of one signedness (a
    /// `uint16 * uint256` is computed at 256 bits); a literal takes the other's type.
    fn common_ty(a: &Ty, b: &Ty) -> Ty {
        match (a, b) {
            (Ty::Lit, t) => t.clone(),
            (Ty::Uint(n), Ty::Uint(m)) => Ty::Uint(*n.max(m)),
            (Ty::Int(n), Ty::Int(m)) => Ty::Int(*n.max(m)),
            (t, _) => t.clone(),
        }
    }

    fn coerce(ty: &Ty, v: Val) -> Val {
        match (ty, &v.ty) {
            (Ty::Bytes(n), Ty::Bytes(m)) if n > m => Var {
                ty: ty.clone(),
                t: format!("(* {} {})", v.t, num(&pow2((n - m) as u32))),
                len: v.len,
            },
            _ => v,
        }
    }

    /// Two operands of one operator, the narrower `bytesN` widened to the other's type.
    fn widen_pair(a: Val, b: Val) -> (Val, Val) {
        match (&a.ty, &b.ty) {
            (Ty::Bytes(n), Ty::Bytes(m)) if n > m => {
                let ty = a.ty.clone();
                (a, Self::coerce(&ty, b))
            }
            (Ty::Bytes(n), Ty::Bytes(m)) if n < m => {
                let ty = b.ty.clone();
                (Self::coerce(&ty, a), b)
            }
            _ => (a, b),
        }
    }

    /// The values of the variables an access chain's index expressions read, so that the
    /// location it names can be found again after they change (`p` in `S storage p = m[i]`
    /// keeps pointing at `i`'s value when bound). `None` when it reads none.
    fn index_capture(&self, e: &'a Expr<'a>) -> R<Option<Env>> {
        let mut ids: Vec<(String, Span)> = vec![];
        let mut cur = e.peel_parens();
        loop {
            match &cur.kind {
                ExprKind::Member(b, _) => cur = b.peel_parens(),
                ExprKind::Index(b, k) => {
                    if let IndexKind::Index(Some(i)) = k {
                        walk::sub_exprs(i, &mut |x| {
                            if let ExprKind::Ident(id) = &x.kind {
                                ids.push((id.as_str().to_string(), x.span));
                            }
                        });
                    }
                    cur = b.peel_parens();
                }
                _ => break,
            }
        }
        let mut cap = Env::new();
        for (n, span) in ids {
            if self.aliases.contains_key(&n) {
                return Err((
                    span,
                    format!(
                        "storage location indexed through storage pointer `{n}` is not supported"
                    ),
                ));
            }
            if let Some(v) = self.env.get(&n) {
                cap.insert(n, v.clone());
            }
        }
        Ok((!cap.is_empty()).then_some(cap))
    }

    /// Resolves a type expression inside `abi.decode(data, (...))`, including array types such as
    /// `Struct[]` and `Lib.Struct[]`.
    fn decode_ty(&self, te: &'a Expr<'a>) -> R<Ty> {
        match &te.peel_parens().kind {
            ExprKind::Type(t) => Ok(self.ty_of_decl(t)),
            ExprKind::Index(inner, IndexKind::Index(len_opt)) => {
                let el = self.decode_ty(inner)?;
                let sz = len_opt.as_deref().and_then(|e| match &e.peel_parens().kind {
                    ExprKind::Lit(lit, _) => {
                        if let ast::LitKind::Number(n) = &lit.kind {
                            u64::try_from(*n).ok()
                        } else {
                            None
                        }
                    }
                    _ => None,
                });
                Ok(Ty::Arr(Box::new(el), sz))
            }
            ExprKind::Ident(i) => {
                let s = i.as_str();
                if let Some(sn) = self.prog.resolve_struct(Some(self.c), None, s) {
                    Ok(Ty::Struct(sn.into()))
                } else if self.contract_named(s).is_some() {
                    Ok(Ty::Contract(s.into()))
                } else if let Some((en, k)) = self.prog.resolve_enum(Some(self.c), None, s) {
                    Ok(Ty::Enum(en.into(), k))
                } else if let Some((_, u)) = self.prog.resolve_udvt(Some(self.c), None, s) {
                    Ok(u.clone())
                } else {
                    Err((te.span, "unsupported type in abi.decode".into()))
                }
            }
            ExprKind::Member(b, m) if matches!(&b.peel_parens().kind, ExprKind::Ident(_)) => {
                let ExprKind::Ident(q) = &b.peel_parens().kind else { unreachable!() };
                let q = q.as_str();
                let m = m.as_str();
                if let Some(sn) = self.prog.resolve_struct(Some(self.c), Some(q), m) {
                    Ok(Ty::Struct(sn.into()))
                } else if let Some((en, k)) = self.prog.resolve_enum(Some(self.c), Some(q), m) {
                    Ok(Ty::Enum(en.into(), k))
                } else if let Some((_, u)) = self.prog.resolve_udvt(Some(self.c), Some(q), m) {
                    Ok(u.clone())
                } else {
                    Err((te.span, "unsupported type in abi.decode".into()))
                }
            }
            _ => Err((te.span, "unsupported type in abi.decode".into())),
        }
    }

    /// Decodes a struct value from `abi.decode`, modelling scalar fields (and nested structs and
    /// opaque bytes/string fields) as deterministic uninterpreted functions of `decode_src` so
    /// specs and code agree on repeated decodes of the same bytes.
    fn decode_struct(&mut self, sn: &str, prefix: &str, decode_src: Option<&str>) -> String {
        let fields = self.prog.struct_fields(sn).cloned().unwrap_or_default();
        let mut ts = vec![];
        let mut lens = vec![];
        for (f, fty) in &fields {
            if let Ty::Struct(inner) = fty {
                ts.push(self.decode_struct(inner, &format!("{prefix}.{f}"), decode_src));
            } else if let (
                Some(src),
                Ty::Bool
                | Ty::Uint(_)
                | Ty::Bytes(_)
                | Ty::Int(_)
                | Ty::Addr
                | Ty::Contract(_)
                | Ty::Enum(..)
                | Ty::Opaque,
            ) = (decode_src, fty)
            {
                let fn_name = format!("|sv_decode.{prefix}.{f}|");
                self.declare_fun(&fn_name, 1, &fty.sort());
                let app = format!("({fn_name} {src})");
                if let Some(r) = fty.range(&format!("({fn_name} sv_b)"))
                    && self.declared_funs.insert(format!("{fn_name}/range"))
                {
                    self.smt.send(&format!(
                        "(assert (forall ((sv_b Int)) (! {r} :pattern (({fn_name} sv_b)))))\n"
                    ));
                }
                ts.push(app);
            } else {
                let v = self.fresh_var(f, fty);
                if matches!(fty, Ty::Arr(_, None)) {
                    lens.push(v.len.clone().unwrap_or_else(|| "0".into()));
                }
                ts.push(v.t);
            }
        }
        ts.extend(lens);
        if ts.is_empty() {
            format!("|S.{sn}.zero|")
        } else {
            format!("(|mk.{sn}| {})", ts.join(" "))
        }
    }

    fn with_env<T>(&mut self, cap: Env, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let mut saved = vec![];
        for (k, v) in cap {
            saved.push((k.clone(), self.env.insert(k, v)));
        }
        let r = f(self);
        for (k, v) in saved {
            match v {
                Some(v) => self.env.insert(k, v),
                None => self.env.remove(&k),
            };
        }
        r
    }

    /// Before a call to f: the index values of each storage argument, for writing it back. A
    /// storage parameter is modelled as a copy written back after the call, which is exact
    /// only when nothing else reaches the same storage during the call, so two storage
    /// arguments with one root, or a callee that names an argument's root, are refused.
    fn storage_arg_caps(
        &self,
        f: &'p Func<'a>,
        args: &[&'a Expr<'a>],
        span: Span,
    ) -> R<Vec<Option<Env>>> {
        let mut caps = vec![];
        let mut paths: Vec<(String, Option<String>)> = vec![];
        // Memory arguments are written back too: one object passed twice would be written back
        // twice, the later copy winning, while the callee's writes through either name were
        // visible through the other.
        let mut mem_roots: Vec<(String, String)> = vec![];
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if i < args.len() && Self::mem_ref_param(p, &f.params[i].1) {
                for r in walk::root(args[i]) {
                    let pn = f.params[i].0.clone();
                    if let Some((_, other)) = mem_roots.iter().find(|(x, _)| *x == r)
                        && (self.mem_param_written(f, &pn) || self.mem_param_written(f, other))
                    {
                        return Err((
                            span,
                            format!(
                                "two memory arguments of `{}` may name the same object, which it writes",
                                f.name
                            ),
                        ));
                    }
                    mem_roots.push((r, pn));
                }
            }
            if p.data_location != Some(ast::DataLocation::Storage) || i >= args.len() {
                caps.push(None);
                continue;
            }
            // A `view`/`pure` function cannot write storage, so a copy of a storage argument is
            // exact without write-back or aliasing restrictions.
            if f.is_static() {
                caps.push(None);
                continue;
            }
            let a = args[i];
            let mut ps = self.lval_storage_paths(a, self.c, &mut FxHashSet::default());
            if let [(n, fld)] = &ps[..]
                && let Some(t) = self.aliases.get(n)
            {
                let fld = fld.clone();
                let aowner = self.alias_owner.get(n).copied().unwrap_or(self.c);
                ps = self
                    .lval_storage_paths(t, aowner, &mut FxHashSet::default())
                    .into_iter()
                    .map(|(r, f)| (r, f.or_else(|| fld.clone())))
                    .collect();
            }
            for pth in &ps {
                if paths.iter().any(|o| Self::storage_paths_overlap(o, pth)) {
                    return Err((
                        span,
                        format!("two storage arguments of `{}` may name the same storage", f.name),
                    ));
                }
            }
            // Filter to contract state variables so a caller's storage parameter name (e.g.
            // `entry`) is not confused with a callee parameter of the same name.
            let callee_owner = self.prog.contract(&f.contract).unwrap_or(self.c);
            let state_ps: Vec<(String, Option<String>)> = ps
                .iter()
                .filter(|(r, _)| self.host.state.iter().any(|s| s.name == *r) || r == "*")
                .cloned()
                .collect();
            if !state_ps.is_empty()
                && self.reaches_storage_paths(
                    callee_owner,
                    self.fn_stmts(f),
                    &state_ps,
                    &mut FxHashSet::default(),
                )
            {
                return Err((
                    span,
                    format!(
                        "`{}` reaches storage it also gets as a storage argument (storage parameters are modelled as copies)",
                        f.name
                    ),
                ));
            }
            // Outside code the callee runs may reenter and change the argument's storage; the
            // copy written back after the call would then overwrite that change.
            if self
                .prog
                .contract(&f.contract)
                .is_none_or(|c| self.calls_out(c, f.item, &mut FxHashSet::default()))
            {
                return Err((
                    span,
                    format!(
                        "`{}` gets a storage argument and may run outside code, which could change that storage before it is written back (storage parameters are modelled as copies)",
                        f.name
                    ),
                ));
            }
            paths.extend(ps);
            caps.push(self.index_capture(a)?);
        }
        Ok(caps)
    }
}

fn wrap(_ty: &Ty, t: &str, lo: &BigInt, hi: &BigInt) -> String {
    let m = hi - lo + 1;
    if lo == &BigInt::from(0) {
        format!("(mod {t} {})", num(&m))
    } else {
        format!("(- (mod (+ {t} {}) {}) {})", num(&-lo), num(&m), num(&-lo))
    }
}

fn enum_index(p: &Program<'_>, e: &str, m: &str) -> Option<usize> {
    p.enum_variants.get(&format!("{e}.{m}")).copied()
}

pub(crate) fn ty_of<'a>(p: &Program<'a>, scope: Option<&Contract<'a>>, t: &'a ast::Type<'a>) -> Ty {
    use ast::{ElementaryType as E, TypeKind as K};
    match &t.kind {
        K::Elementary(e) => match e {
            E::Bool => Ty::Bool,
            E::Address(_) => Ty::Addr,
            E::UInt(n) => Ty::Uint(n.bits()),
            E::Int(n) => Ty::Int(n.bits()),
            E::FixedBytes(n) => Ty::Bytes(n.bytes() as u16 * 8),
            _ => Ty::Opaque,
        },
        K::Mapping(m) => {
            Ty::Map(Box::new(ty_of(p, scope, &m.key)), Box::new(ty_of(p, scope, &m.value)))
        }
        K::Array(a) => Ty::Arr(
            Box::new(ty_of(p, scope, &a.element)),
            a.size.as_deref().and_then(|e| crate::prog::array_size(&p.const_sizes, e)),
        ),
        K::Function(f) if f.visibility() != Some(ast::Visibility::External) => {
            let params = f.parameters.iter().map(|v| ty_of(p, scope, &v.ty)).collect();
            let rets = f.returns().iter().map(|v| ty_of(p, scope, &v.ty)).collect();
            Ty::Fn(Box::new((params, rets)))
        }
        K::Custom(path) => {
            let segs: Vec<&str> = path.segments().iter().map(|s| s.as_str()).collect();
            let (qual, n) = match segs.as_slice() {
                [.., q, n] => (Some(*q), *n),
                [n] => (None, *n),
                [] => (None, ""),
            };
            if let Some((canon, k)) = p.resolve_enum(scope, qual, n) {
                Ty::Enum(canon.into(), k)
            } else if qual.is_none() && p.contract(n).is_some() {
                Ty::Contract(n.into())
            } else if let Some(canon) = p.resolve_struct(scope, qual, n) {
                Ty::Struct(canon.into())
            } else if let Some((_, u)) = p.resolve_udvt(scope, qual, n) {
                u.clone()
            } else {
                Ty::Opaque
            }
        }
        _ => Ty::Opaque,
    }
}

/// Overload resolution: among same-name, same-arity functions, the one whose parameter types
/// accept the arguments (exact matches preferred, then implicit widening, then literals).
/// Name of a user-defined value type (or other named type) a parameter is declared with.
fn decl_type_name(ty: &ast::Type<'_>) -> Option<String> {
    match &ty.kind {
        ast::TypeKind::Custom(p) => Some(p.last().as_str().to_string()),
        _ => None,
    }
}

fn pick<'q, 'a>(funcs: &'q [Func<'a>], name: &str, args: &[Val]) -> Option<&'q Func<'a>> {
    let cands: Vec<&Func<'a>> =
        funcs.iter().filter(|f| f.name == name && f.params.len() == args.len()).collect();
    pick_in(cands, args)
}

fn pick_in<'q, 'a>(cands: Vec<&'q Func<'a>>, args: &[Val]) -> Option<&'q Func<'a>> {
    if cands.len() <= 1 {
        return cands.into_iter().next();
    }
    let score = |p: &Ty, a: &Ty| -> Option<u32> {
        match (p, a) {
            _ if p == a => Some(3),
            (Ty::Uint(n), Ty::Uint(m)) if n >= m => Some(2),
            (Ty::Bytes(n), Ty::Bytes(m)) if n >= m => Some(2),
            (Ty::Int(n), Ty::Int(m)) if n >= m => Some(2),
            (Ty::Int(n), Ty::Uint(m)) if n > m => Some(1),
            (Ty::Uint(_) | Ty::Bytes(_) | Ty::Int(_) | Ty::Enum(..), Ty::Lit) => Some(1),
            (Ty::Addr, Ty::Contract(_)) | (Ty::Contract(_), Ty::Addr) => Some(1),
            (Ty::Opaque, _) | (_, Ty::Opaque) => Some(0),
            _ => None,
        }
    };
    cands
        .into_iter()
        .filter_map(|f| {
            let mut tot = 0;
            for ((_, p), a) in f.params.iter().zip(args) {
                tot += score(p, &a.ty)?;
            }
            Some((tot, f))
        })
        .max_by_key(|(t, _)| *t)
        .map(|(_, f)| f)
}

/// Bitvector view of an Int term: SSA names defined by a term are viewed through their
/// definition (so shifts and masks chain in bitvectors); other in-range variables get a twin.
fn bv_view(
    t: &str,
    n: u32,
    defs: &FxHashMap<String, String>,
    ranges: &FxHashMap<String, crate::interval::Interval>,
    declared: &mut FxHashSet<String>,
    pending: &mut Vec<String>,
    depth: usize,
) -> String {
    crate::interval::to_bv(t, n, &mut |a: &str| {
        if depth < 24
            && let Some(d) = defs.get(a)
        {
            let r = bv_view(d, n, defs, ranges, declared, pending, depth + 1);
            if r.len() < 20_000 {
                return Some(r);
            }
        }
        let (lo, hi) = ranges.get(a)?;
        if lo < &BigInt::from(0) || hi >= &pow2(n) {
            return None;
        }
        let tw = format!("|{}#bv{n}|", a.trim_matches('|'));
        if declared.insert(tw.clone()) {
            pending.push(format!(
                "(declare-const {tw} (_ BitVec {n}))\n(assert (= {a} (bv2nat {tw})))\n"
            ));
        }
        Some(tw)
    })
}

/// Modifier lists with the parameter bindings they run under.
type ModifierSources<'a> = Vec<(&'a [ast::Modifier<'a>], Vec<(String, Ty, Val)>)>;

/// Whether EVM code whose first bytes are `code` (initcode, followed by data), run from its
/// start, goes straight to a halt (STOP, RETURN, REVERT, INVALID) within those bytes through
/// stack, arithmetic, environment-reading, memory and code-copying operations only: no jump,
/// call, creation, log, storage write or self-destruct, so the creation runs no other code and
/// writes nothing outside the new account. SSTORE2's prefix (`600b380380600b5f395ff3`:
/// CODECOPY the data, RETURN it) is one.
pub(crate) fn quiet_initcode(code: &[u8]) -> bool {
    let mut pc = 0;
    while pc < code.len() {
        let op = code[pc];
        match op {
            0x00 | 0xf3 | 0xfd | 0xfe => return true,
            // PUSH1..PUSH32: the immediate must lie within the prefix
            0x60..=0x7f => {
                pc += 1 + (op - 0x5f) as usize;
                continue;
            }
            0x01..=0x0b
            | 0x10..=0x1e
            | 0x20
            | 0x30..=0x3a
            | 0x3d
            | 0x40..=0x4a
            | 0x50..=0x53
            | 0x58..=0x5a
            | 0x5e
            | 0x5f
            | 0x80..=0x9f => {}
            _ => return false,
        }
        pc += 1;
    }
    false
}

/// The fields of a struct that are dynamic arrays, whose lengths the struct's datatype keeps in
/// hidden fields `|S.f.length|` after the declared ones.
fn dyn_fields(fields: &[(String, Ty)]) -> Vec<String> {
    fields.iter().filter(|(_, t)| matches!(t, Ty::Arr(_, None))).map(|(f, _)| f.clone()).collect()
}

/// How a spec function's body reaches the function itself.
enum Recursion {
    None,
    Direct,
    Mutual,
}

/// What a fresh solver found of a universal statement over a model's values.
#[derive(Clone, Debug)]
enum Residual {
    Holds,
    /// binder values where it is false
    Witness(Vec<(String, String)>),
    Unknown,
}

/// Decides each residual (a universal statement over a model's values, as z3's evaluator left
/// it, or `false`) with one fresh z3 run.
fn decide_residuals(
    dt_decls: &str,
    rs: &[(usize, Vec<usize>, crate::sexp::Sexp)],
    ms: u64,
) -> Vec<Residual> {
    use crate::sexp::Sexp;
    let mut out = vec![Residual::Unknown; rs.len()];
    let mut script = String::from("(set-option :timeout 2000)\n");
    script.push_str(dt_decls);
    let mut asked = vec![];
    for (i, (_, _, r)) in rs.iter().enumerate() {
        if r.as_atom() == Some("false") {
            out[i] = Residual::Witness(vec![]);
            continue;
        }
        let Some((binders, body)) = ground::forall_parts(r) else { continue };
        let ws: Vec<String> = (0..binders.len()).map(|j| format!("|w!{j}|")).collect();
        let to: Vec<Sexp> = ws.iter().map(|w| Sexp::Atom(w.clone())).collect();
        let body = ground::instantiate(body, &binders, &to);
        script.push_str(&format!("(echo \"@{i}\")\n(push 1)\n"));
        for (w, (_, sort)) in ws.iter().zip(&binders) {
            script.push_str(&format!("(declare-const {w} {sort})\n"));
        }
        script.push_str(&format!(
            "(assert (not {body}))\n(check-sat)\n(get-value ({}))\n(pop 1)\n",
            ws.join(" ")
        ));
        asked.push((i, binders));
    }
    if asked.is_empty() {
        return out;
    }
    let Some(resp) = crate::smt::run_script(&script, ms) else { return out };
    // the responses after each marker: any errors, the answer, the values
    let mut segs: FxHashMap<usize, Vec<Sexp>> = FxHashMap::default();
    let mut cur = None;
    for r in resp {
        if let Some(i) = r
            .as_atom()
            .and_then(|a| a.trim_matches('"').strip_prefix('@'))
            .and_then(|i| i.parse().ok())
        {
            cur = Some(i);
            continue;
        }
        if let Some(i) = cur {
            segs.entry(i).or_default().push(r);
        }
    }
    for (i, binders) in asked {
        let Some(seg) = segs.get(&i) else { continue };
        match seg.as_slice() {
            [ans, _] if ans.as_atom() == Some("unsat") => out[i] = Residual::Holds,
            [ans, vals] if ans.as_atom() == Some("sat") && vals.head() != Some("error") => {
                let Some(pairs) = vals.as_list() else { continue };
                let wit: Option<Vec<(String, String)>> = binders
                    .iter()
                    .zip(pairs)
                    .map(|((n, _), p)| Some((n.clone(), p.as_list()?.get(1)?.to_string())))
                    .collect();
                if let Some(w) = wit.filter(|w| w.len() == binders.len()) {
                    out[i] = Residual::Witness(w);
                }
            }
            _ => {}
        }
    }
    out
}
