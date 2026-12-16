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
        ByteSymbol, Ident, Span,
        data_structures::map::{FxHashMap, FxHashSet},
        sym,
    },
};
use std::collections::{BTreeMap, BTreeSet};

mod bytes;
mod foreign;
mod ground;
mod horn;
mod infer;
mod libraw;
mod loop_head;
mod sample;
mod structlen;
mod yul;

pub(crate) use sample::{Concrete, Sample, SampleBudget};

#[derive(Clone, Debug)]
pub(crate) struct Var {
    pub ty: Ty,
    pub t: String,
    pub len: Option<String>,
}
pub(crate) type Val = Var;
type Env = BTreeMap<String, Var>;
type R<T> = Result<T, (Span, String)>;

/// The index expressions of one compound assignment's lvalue, evaluated once and reused for its
/// read and its write.
struct LValuePins {
    targets: FxHashSet<usize>,
    values: FxHashMap<usize, Val>,
}

/// The first budget of an obligation's grounded query; the rest of its budget comes after the
/// full query (see `Enc::check`).
const GROUND_FIRST_MS: u64 = 3000;

/// The most bits a power or shift folds into a decimal literal. A spec check substitutes
/// sampled values, so an exponent of 2^25 would otherwise write a 10 MB literal to the solver;
/// larger powers keep the symbolic encoding a proof uses.
const LITERAL_POW_BITS: u64 = 1 << 16;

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
    /// Each warning, with the source it is about when it has one.
    pub warnings: Vec<(String, Option<Span>)>,
    /// What inference concluded about each loop of the function (its real run).
    pub inferred: Vec<infer::Inferred>,
    /// The head of each loop the real run reached, in the order it reached them.
    pub loop_heads: Vec<loop_head::LoopHead>,
}

pub(crate) use loop_head::LoopHead;

#[derive(Clone)]
struct Frame {
    rets: Vec<(String, Ty)>,
    exits: Vec<(String, Env)>,
}

/// A modifier running around a function body (see `Vc::exec_fn_body_inner`), for its `_`.
#[derive(Clone)]
struct Ph<'p, 'a> {
    f: &'p Func<'a>,
    /// The modifier (or the body, past the last) that `_` runs.
    next: usize,
    /// The function's locals (its parameters and returns) as the modifier received them: each
    /// `_` runs the body from these.
    entry: Env,
    /// The function's locals as the last `_` left them: its returns hold what that run
    /// returned, and the modifier's end gives them back.
    cur: Env,
    /// How many times `_` has run.
    runs: usize,
}

#[derive(Clone)]
struct LoopCtx {
    breaks: Vec<(String, Env)>,
    conts: Vec<(String, Env)>,
    /// How many scopes of `decl_scopes` were open where the loop starts: a `break` or
    /// `continue` leaves the ones its body opened since.
    depth: usize,
}

/// What a name stood for just before a declaration of it in a scope (see `Vc::note_decl`).
#[derive(Clone)]
struct Decl<'a> {
    name: String,
    /// The key of the declared local in the maps of storage pointers (see `Vc::key`).
    key: String,
    slocal: bool,
    alias: Option<&'a Expr<'a>>,
    alias_env: Option<Env>,
    /// The outer local's value, or none when the name was unbound or a state variable that
    /// this declaration held apart (`stashed`).
    val: Option<Var>,
    /// The declaration moved a state variable of its name to `Vc::st_key`.
    stashed: bool,
    /// The name was a calldata local or parameter.
    calldata: bool,
}

/// Env keys of the record of the running frame's latest external call (see `Vc::rd_note`),
/// bound while the verified function's postconditions read it: how many calls every path has
/// made so far (`0`, `1`, `2` for more than one, any other term where paths disagree or a
/// loop may call), and that call's success flag, return data length and first return data word.
const RD_N: &str = "@rd.n";
const RD_OK: &str = "@rd.ok";
const RD_SIZE: &str = "@rd.size";
const RD_WORD: &str = "@rd.word";

/// Env key of the flag that the running path has passed the verified function's
/// `@custom:succeeds-to-here` statement (see `Vc::live_marks`).
const REACHED: &str = "@succeeds.reached";

/// The spec builtins over the latest external call of the function body: its success flag, the
/// length of its return data, and the first 32 bytes of that data as a word (zero bytes past its
/// end, so a shorter return gives a word whose low bytes are zero).
pub(crate) const RD_BUILTINS: [&str; 3] =
    ["__call_success", "__returndatasize", "__returndataword"];

/// Whether spec text names a return data builtin.
fn rd_mentioned(text: &str) -> bool {
    RD_BUILTINS.iter().any(|b| text.contains(b))
}

/// Where the return data builtins may be read (see `RD_BUILTINS`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum RdSpec {
    /// Nowhere: preconditions, invariants, statement specs, other contracts' specs.
    Off,
    /// The verified function's own postconditions: its body must make exactly one call on
    /// every path.
    Own,
    /// The postconditions of an internal function a call uses as its summary: the callee's own
    /// proof checked that it calls once.
    Summary,
}

/// Storage pointers' targets, captured index values and names (see `Vc::ptr_state`).
type PtrState<'a> = (FxHashMap<String, &'a Expr<'a>>, FxHashMap<String, Env>, FxHashSet<String>);

/// The caller's state just before a `try` call's external frame runs: the receiver, options and
/// arguments have run, so their writes remain on the catch paths, while the callee's effects do
/// not.
struct TryCheckpoint<'a> {
    guard: String,
    env: Env,
    ptrs: PtrState<'a>,
}

fn clone_ptr_state<'a>(p: &PtrState<'a>) -> PtrState<'a> {
    (p.0.clone(), p.1.clone(), p.2.clone())
}

/// Adds a live branch's pointer state to a `try` join: no path through a `try` may leave
/// storage pointers pointing where another live path does not.
fn join_ptr_state<'a>(joined: &mut Option<PtrState<'a>>, guard: &str, ptrs: PtrState<'a>) -> bool {
    if guard == "false" {
        return true;
    }
    match joined {
        Some(prev) => Vc::same_ptrs(prev, &ptrs),
        None => {
            *joined = Some(ptrs);
            true
        }
    }
}

pub(crate) struct Opts {
    pub strict: bool,
    /// Infer loop invariants and termination measures (see `infer`).
    pub infer: bool,
    /// Also try a guard's bound alone as a loop's measure when no distance decreases.
    pub bound_measures: bool,
}

/// Solidity's global functions the call dispatch gives their builtin meaning (see
/// `Vc::calls_global`).
const GLOBAL_FNS: &[&str] = &[
    "require",
    "assert",
    "revert",
    "keccak256",
    "sha256",
    "ripemd160",
    "ecrecover",
    "addmod",
    "mulmod",
    "selfdestruct",
    "gasleft",
    "blockhash",
];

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
    ph: Vec<Ph<'p, 'a>>,
    unchecked: bool,
    spec: bool,
    bound: Vec<String>,
    strict: bool,
    fails: Vec<Failure>,
    checks: usize,
    cex_terms: Vec<(String, String)>,
    depth: usize,
    declared_funs: FxHashSet<String>,
    /// Interned bytes of string literals longer than 32 bytes to the index that names their
    /// constant (`|strl.N|`).
    str_lits: FxHashMap<ByteSymbol, usize>,
    splits: Vec<String>,
    /// The `value:` option of the call being evaluated (ETH it sends), consumed by external_call.
    call_value: Option<String>,
    /// Options of a member call (`r().call{gas: g()}`) waiting for its receiver, which runs first.
    pending_opts: Option<&'a ast::NamedArgList<'a>>,
    /// Invariant terms assumed at function entry, before any branch: every path implies them, so a
    /// later check of the identical term (the state it reads is unchanged) needs no solver call.
    inv_entry: FxHashSet<String>,
    /// Path conditions under which the function reverts (revert, a failing require, a panic): a
    /// succeeds_if proof shows none is reachable. Loop havoc over-approximates the reachable
    /// states, so proving them unreachable is sound.
    pub(crate) revert_sites: Vec<String>,
    /// The span of the call a try statement makes: a revert there runs a catch clause instead of
    /// reverting us.
    try_call: Option<Span>,
    /// The caller state after a `try` call's receiver, options and arguments ran (see
    /// `TryCheckpoint`).
    try_checkpoint: Option<TryCheckpoint<'a>>,
    /// Whether this VC runs a constructor: this contract's address holds no code until it
    /// returns, so outside code it calls cannot call back in (see `external_call`).
    in_ctor: bool,
    /// The function verified is external: only its callers' frames, never code of its own
    /// contract, run after it halts (see `selfdestruct`).
    halt_ok: bool,
    /// While the call being made is a `delegatecall` (see `external_call`).
    delegate: bool,
    /// While computing what entry points open under the reentrancy lock may write: their external
    /// calls run under the same lock, so they reach only those entry points again.
    lock_modset: std::cell::Cell<bool>,
    /// Every name each body `modset_raw` or `mem_param_writes` is walking declares, innermost
    /// last; empty while `effects` walks the running body, whose names are `frame_names`.
    effect_frames: std::cell::RefCell<Vec<FxHashSet<String>>>,
    /// The contract whose functions each body `effects` walks calls by bare name, innermost
    /// last: a library function's unqualified calls run in the library, not in the caller.
    walk_scope: std::cell::RefCell<Vec<&'p Contract<'a>>>,
    /// For each block (or for statement) being executed, innermost last: the names it has
    /// declared so far, with what each stood for just before its declaration (see
    /// `note_decl`), put back when the block ends.
    decl_scopes: Vec<Vec<Decl<'a>>>,
    /// For each call whose body runs, innermost last: the storage returns its body bound,
    /// once a modifier's `_` held them apart from the modifier's own names.
    #[allow(clippy::type_complexity)]
    ret_ptr_stash: Vec<Option<Vec<(String, bool, Option<&'a Expr<'a>>, Option<Env>)>>>,
    /// Calls `loop_targets` found writing a memory reference argument: (callee, argument root).
    mem_call_writes: std::cell::RefCell<Vec<(String, String)>>,
    /// `mem_param_written` answers, by function item address and parameter (see there).
    mem_written: std::cell::RefCell<FxHashMap<(usize, String), bool>>,
    /// While `mem_param_writes` walks a body, the calls it meets that pass a memory object to
    /// a memory parameter: callee, parameter, and the roots of the argument. Such a walk asks
    /// only that, so `call_effects` records the call instead of asking about the callee, and
    /// skips the callee's state writes (`modset_raw`), which never name a parameter.
    mem_walk: std::cell::RefCell<Option<MemCalls<'p, 'a>>>,
    pub split_wins: usize,
    ranges: FxHashMap<String, crate::interval::Interval>,
    defs: FxHashMap<String, String>,
    warnings: Vec<(String, Option<Span>)>,
    /// `@custom:reveal f(..)` being evaluated: unfold the opaque function declared by
    /// `f` once (the declaration the call resolves to, never another of its name).
    reveal: Option<&'p Func<'a>>,
    /// While set, every function a spec's call resolves to, with the call's span (see
    /// `resolve_reveal` and `spec_calls`).
    call_log: Option<Vec<(Span, &'p Contract<'a>, &'p Func<'a>)>>,
    /// Where the return data builtins may be read now.
    rd_spec: RdSpec,
    /// structs whose invariant was already checked against the zero value in this function
    zero_checked: FxHashSet<String>,
    /// the function being verified (lemma cycles)
    cur_fn: Option<(String, String)>,
    /// The item span of the function verified now (see `cur_fn`), which tells its overloads
    /// apart.
    cur_fn_span: Option<Span>,
    /// The item spans of the functions being unfolded (see `unfolding`), in the same order.
    unfolding_spans: Vec<Span>,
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
    /// storage-pointer locals (and storage return variables) of the running function
    slocals: FxHashSet<String>,
    /// calldata parameters of the function whose body runs (the verified one, or an inlined
    /// callee while its body runs; none in modifier and base constructor bodies), by key (see
    /// `key`)
    cd_params: FxHashSet<String>,
    /// every name the running body declares (parameters, returns, locals), which may shadow a
    /// state variable of the same name
    frame_names: FxHashSet<String>,
    /// Memory references of the running body that an assignment may have made share memory
    /// (see `memalias::check`).
    mem_shared: FxHashSet<String>,
    /// Memory locals that are only another name for a memory reference (see
    /// `memalias::must_alias`): each declaration's key, to the key of the reference it names,
    /// which every identifier of the local resolves to (`resolve_at`).
    mem_rename: FxHashMap<String, String>,
    /// The verified function may havoc its memory references after a call that writes a
    /// memory argument which may share its memory (see `mem_havoc_call`): no loop or assembly
    /// in its body or modifiers, HIR mode.
    mem_havoc_ok: bool,
    /// The call depth whose next `write_back_storage_params` havocs every memory reference of
    /// the running function (see `mem_havoc_call`).
    mem_havoc: Option<usize>,
    /// How many `_` runs of the function body are under way: the modifier locals each holds
    /// apart are out of the havoc's reach.
    mem_under_ph: usize,
    /// values of the callee's names a pointer returned by a function was built from
    alias_env: FxHashMap<String, Env>,
    /// Index expressions pinned for the compound assignment being evaluated (see `eval_index`).
    lvalue_pins: Vec<LValuePins>,
    /// the location a just-inlined function's storage return points at
    ret_alias: Option<(&'a Expr<'a>, Env)>,
    ret_alias_out: Option<(&'a Expr<'a>, Env)>,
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
    /// The heads of the loops the real run reached (see `loop_head`).
    loop_heads: Vec<loop_head::LoopHead>,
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
    /// Addresses this VC created with the code of a contract of the program (`new C`, or
    /// `create2` of `type(C).creationCode`), whose constructors run no outside code: each holds
    /// C's code or, where creation failed, none. Forgotten at any call that may run outside code.
    known_code: Vec<(String, String)>,
    /// Facts about terms a quantified spec's body built from its binders (hashes of them),
    /// one frame per quantifier being evaluated: `quant` makes them part of its body.
    pub(crate) quant_facts: Vec<Vec<String>>,
    /// A name the compiler did not resolve while a storage pointer of that name is bound (see
    /// `key_at`): the function is not verified.
    unresolved: std::cell::RefCell<Option<(Span, String)>>,
    /// Where assembly may have written memory outside the model in this run (a copy of symbolic
    /// extent, see `yul::y_clobber_symbolic`), and the refusal that it reached an obligation.
    mem_escape: Option<Span>,
    mem_escape_err: Option<(Span, String)>,
    /// The state variables (and, with `true`, the array lengths) whose value the constructor
    /// being verified leaves is asked for (see `infer_ctor_fixed`).
    pub(crate) ctor_probe: Vec<(String, bool)>,
    /// Of those, each one constant on every normal exit of the constructor: the variable and
    /// the invariant that says so.
    pub(crate) ctor_fixed: Vec<(String, String)>,
    /// The storage path whose next evaluation is no read for `@custom:read-requires`: a
    /// write's target, or the base of an index chain the chain's own read checks (see
    /// `read_check`). It applies to that one evaluation only.
    hook_skip: Option<&'a Expr<'a>>,
    /// The index values a skipped index chain of a hooked variable evaluated, outermost first.
    hook_keys: Vec<String>,
    /// The expressions being evaluated, innermost last: where a rational value is used (see
    /// `real_use_ok`).
    eval_stack: Vec<&'a Expr<'a>>,
    /// Evaluating a `@custom:check`, which runs as an instrumented revert of code: no rational
    /// goes there.
    in_check: bool,
    /// The `@custom:succeeds-to-here` statement of the function being verified, when it has
    /// one: its succeeds-if then promises only that this statement is reached without a
    /// revert. Whether the path has reached it is the env's `REACHED` flag.
    live_marks: FxHashSet<Span>,
    /// The solver time left to decide specs at samples (see `SampleBudget`); none outside
    /// `--spec-check`.
    pub(crate) sample_budget: Option<sample::SampleBudget>,
}

fn is_atom(t: &str) -> bool {
    !t.contains(' ')
}

impl<'p, 'a> Vc<'p, 'a> {
    pub(crate) fn new(prog: &'p Program<'a>, c: &'p Contract<'a>, mut smt: Smt, o: &Opts) -> Self {
        if !prog.structs.is_empty() {
            let heads: Vec<String> =
                prog.structs.iter().map(|(n, _)| format!("(|S.{n}| 0)")).collect();
            let ctors: Vec<String> = prog
                .structs
                .iter()
                .map(|(n, fs)| {
                    let fields = structlen::ctor_fields(n, fs);
                    format!("((|mk.{n}| {}))", fields.join(" "))
                })
                .collect();
            let mut pre = format!(
                "(declare-datatypes ({}) ({}))
",
                heads.join(" "),
                ctors.join(" ")
            );
            // every zero value first: a field's zero may be another struct's (in an array)
            for (n, _) in &prog.structs {
                pre.push_str(&format!(
                    "(declare-const |S.{n}.zero| |S.{n}|)
"
                ));
            }
            for (n, fs) in &prog.structs {
                for (f, t) in fs {
                    pre.push_str(&format!(
                        "(assert (= (|{n}.{f}| |S.{n}.zero|) {}))
",
                        t.zero()
                    ));
                }
                pre.push_str(&structlen::zero_lens(n, fs));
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
            str_lits: FxHashMap::default(),
            splits: vec![],
            split_wins: 0,
            call_value: None,
            pending_opts: None,
            inv_entry: FxHashSet::default(),
            revert_sites: vec![],
            try_call: None,
            try_checkpoint: None,
            in_ctor: false,
            halt_ok: false,
            delegate: false,
            lock_modset: std::cell::Cell::new(false),
            effect_frames: Default::default(),
            walk_scope: Default::default(),
            decl_scopes: vec![],
            ret_ptr_stash: vec![],
            mem_call_writes: Default::default(),
            mem_written: Default::default(),
            mem_walk: Default::default(),
            ranges: Default::default(),
            defs: Default::default(),
            warnings: vec![],
            reveal: None,
            call_log: None,
            rd_spec: RdSpec::Off,
            zero_checked: FxHashSet::default(),
            cur_fn: None,
            cur_fn_span: None,
            unfolding_spans: vec![],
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
            slocals: FxHashSet::default(),
            cd_params: FxHashSet::default(),
            frame_names: FxHashSet::default(),
            mem_shared: FxHashSet::default(),
            mem_rename: FxHashMap::default(),
            mem_havoc_ok: false,
            mem_havoc: None,
            mem_under_ph: 0,
            alias_env: Default::default(),
            lvalue_pins: vec![],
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
            loop_heads: vec![],
            horn_hints: FxHashMap::default(),
            cur_func: None,
            failed_goals: vec![],
            creation_code: FxHashMap::default(),
            quiet_initcode: FxHashSet::default(),
            known_code: vec![],
            quant_facts: vec![],
            unresolved: Default::default(),
            mem_escape: None,
            mem_escape_err: None,
            ctor_probe: vec![],
            ctor_fixed: vec![],
            hook_skip: None,
            hook_keys: vec![],
            eval_stack: vec![],
            in_check: false,
            live_marks: FxHashSet::default(),
            sample_budget: None,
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
        let mut hdr: Vec<&'a ast::VariableDefinition<'a>> =
            item.header.parameters.iter().chain(item.header.returns()).collect();
        for m in item.header.modifiers.iter() {
            let name = m.name.last().as_str();
            match c.modifiers.get(name) {
                Some(md) => {
                    stmts.extend(md.body.iter().flat_map(|b| b.stmts.iter()));
                    hdr.extend(md.header.parameters.iter());
                }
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
        let quiet = self.quiet_initcode_locals(c, &stmts, &hdr);
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::Assembly(a) => {
                        let mut w = BTreeSet::new();
                        let mut all = false;
                        yul::asm_effects(
                            &a.block,
                            &mut w,
                            &mut all,
                            false,
                            &|i| i.as_str().to_string(),
                            &quiet,
                        );
                        out |= all;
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
                if let ExprKind::Ident(b) = &base.kind {
                    let b = b.as_str();
                    if (b == "abi" && self.prog.global(b)) || self.prog.udvt_named(base).is_some() {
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
                let cands = self.prog.using_fns(m, n);
                // the array builtins call out nowhere; a bound library method of their name may
                if matches!(m, "push" | "pop") && cands.is_empty() {
                    return false;
                }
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
        let n = crate::hir::Names::display(n);
        let why = format!(
            "`{n}`, set in assembly, may hold a word outside enum `{en}` where Solidity uses it"
        );
        self.must_hold(&r, &why, span)
    }

    // ---------------------------------------------------------------- SMT helpers
    fn fresh(&mut self, base: &str) -> String {
        self.n += 1;
        // A local's key names its symbols as its name does (`x@12` is `x`).
        let base = crate::hir::Names::strip_keys(base);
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
        // binder symbols are `|name!k|`.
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

    fn assume(&mut self, phi: &str) {
        if phi == "true" || self.guard == "false" {
            return;
        }
        // A quantified fact goes behind an activation symbol, asserted one way only: queries
        // switch it on with |qon|, and a grounded query replaces it by its instances.
        let mut phi = phi.to_string();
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
        self.mem_escape_hit();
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
        // (588 of 593 under 3 s in one large contract), while one it cannot prove costs its
        // whole budget: it first gets GROUND_FIRST_MS, and the rest of its budget only after
        // the full query left the obligation unknown.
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
        // A model of the grounded query refutes the goal itself only where skolemizing the goal
        // kept its meaning (`ground::skolem_exact`); otherwise the goal checked was stronger.
        let exact = ground::skolem_exact(&g0);
        self.refine(parts, &goal, &idx, ms, exact)
    }

    /// The model-based instantiation loop of `ground_query`.
    fn refine(
        &mut self,
        mut parts: Vec<String>,
        goal: &str,
        idx: &ground::Indices,
        ms: u64,
        exact: bool,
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
        // a fact the model was judged to satisfy statement by statement, with several universal
        // statements in it: checking one with the others taken as true says nothing of a
        // disjunction of them, so such a model refutes nothing
        let mut partial = false;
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
                partial |= paths.len() > 1;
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
                decide_residuals(&residuals, left.clamp(1000, 10_000))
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
                return if exact && !partial { Ground::Refuted(cex) } else { Ground::Open };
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
                        } else if again
                            && !strong.iter().any(|(j, _)| j == k)
                            && let Some(st) = ground::node_at(&facts[*k].1, path)
                                .and_then(ground::forall_parts)
                                .and_then(|(b, body)| ground::frame_strengthening(&b, body))
                        {
                            // a frame condition over a havocked array: its strengthening
                            // gives z3 a model that satisfies it at every key
                            let (q, phi) = &facts[*k];
                            let w = ground::weaken(&ground::replace_at(phi, path, st), true, idx);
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
                    self.mem_escape_hit();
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
            self.mem_escape_hit();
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
    /// `@custom:check P`: the claim runs as an instrumented revert (`--instrument`), so a path
    /// where it is false reverts and every later step may use it. If the solver proves it here
    /// anyway, say so: the runtime check can become a proof.
    fn runtime_check(&mut self, sp: &Spec<'a>) -> R<()> {
        let outer = std::mem::replace(&mut self.in_check, true);
        let v = self.eval_spec(sp.expr);
        self.in_check = outer;
        let v = v?;
        self.mem_escape_hit();
        self.checks += 1;
        if self.guard != "false" && v.t != "true" {
            let guard = self.guard.clone();
            self.smt.role = Some(Role::Advisory);
            if matches!(self.smt.check(&guard, &v.t, &[]), Res::Unsat) {
                let w = format!(
                    "note: `@custom:check {}` is proved here: it can become an @custom:assert (statement) or @custom:requires (function), with no runtime check",
                    sp.text
                );
                self.warn(w, None);
            }
        }
        self.reverts_if(&format!("(not {})", v.t));
        self.assume(&v.t);
        Ok(())
    }

    fn iface_env(
        &mut self,
        f: &'p Func<'a>,
        args: &[Val],
        rets: &[Val],
        value: &str,
    ) -> R<(Env, Vec<String>)> {
        // The call's arguments and returns bind as the interface's types take them (see
        // `bind_as`), before anything of the caller's environment is set aside.
        let mut params = vec![];
        for ((_, ty), a) in self.keyed_params(f).iter().zip(args) {
            params.push(Self::bind_as(ty, a, f.span)?);
        }
        let mut outs = vec![];
        for ((_, ty), a) in self.keyed_rets(f).iter().zip(rets) {
            outs.push(Self::bind_as(ty, a, f.span)?);
        }
        let saved = std::mem::take(&mut self.env);
        for k in ["this", "block.timestamp"] {
            if let Some(v) = saved.get(k) {
                self.env.insert(k.to_string(), v.clone());
            }
        }
        // in the callee, msg.sender is the calling contract and msg.value what the call sends
        if let Some(v) = saved.get("this") {
            self.env.insert("msg.sender".to_string(), v.clone());
        }
        self.env.insert("msg.value".to_string(), Self::val(Ty::Uint(256), value));
        for ((n, ty), a) in self.keyed_params(f).iter().zip(params) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
        }
        for ((n, ty), a) in self.keyed_rets(f).iter().zip(outs) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
        }
        let keys = self.ret_keys(f);
        let r = std::mem::replace(&mut self.rets, keys);
        Ok((saved, r))
    }
    fn iface_requires(&mut self, f: &'p Func<'a>, args: &[Val], value: &str, span: Span) -> R<()> {
        let (saved, rets) = self.iface_env(f, args, &[], value)?;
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
    fn iface_succeeds(&mut self, f: &'p Func<'a>, args: &[Val], value: &str) -> R<String> {
        let (saved, rets) = self.iface_env(f, args, &[], value)?;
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
    fn iface_ensures(
        &mut self,
        f: &'p Func<'a>,
        args: &[Val],
        out: &[Val],
        value: &str,
        _span: Span,
    ) -> R<()> {
        let (saved, rets) = self.iface_env(f, args, out, value)?;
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
                self.smt.send(&format!(
                    "(assert {r})
"
                ));
            }
            let fv = self.field_var(sn, f, ty, t);
            self.env.insert(f.clone(), fv);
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
        crate::walk::root_idents(e).iter().any(|r| {
            let n = self.sname(r);
            c.state.iter().any(|s| s.name == n && !s.ghost)
                || self.aliases.get(&self.key(r)).is_some_and(|t| {
                    crate::walk::root_idents(t).iter().any(|r2| {
                        let n2 = self.sname(r2);
                        c.state.iter().any(|s| s.name == n2)
                    })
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
        let vals =
            order_named_call_args(&lf.item.header.parameters, args, 0, vals, &lf.name, sp.span)?;
        let saved = self.env.clone();
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, lc);
        let mut bound = vec![];
        for ((_, ty), a) in self.keyed_params(lf).iter().zip(&vals) {
            bound.push(Self::bind_as(ty, a, sp.span)?);
        }
        for ((n, ty), a) in self.keyed_params(lf).iter().zip(bound) {
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
        }
        let r = (|| -> R<()> {
            // The lemma was proved for parameter values in their types' ranges only.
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
                self.warn(w, None);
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
    /// without a succeeds-if, or whose succeeds-if holds only up to a marked statement, carries
    /// nothing, since the application of an input on which it reverts is arbitrary. Left out of
    /// the proofs the function's own proof rests on.
    fn pure_contract_axiom(
        &mut self,
        c: &'p Contract<'a>,
        f: &'p Func<'a>,
        fname: &str,
    ) -> R<Option<(Vec<String>, crate::sexp::Sexp)>> {
        if f.ensures.is_empty() || f.succeeds.is_empty() || f.rets.len() != 1 {
            return Ok(None);
        }
        // A succeeds-if that holds only up to a `@custom:succeeds-to-here` statement says
        // nothing of a return.
        let marks = &self.prog.succeeds_marks;
        let mut marked = false;
        for s in self.fn_stmts(f) {
            walk::all_stmts(s, &mut |x| marked |= marks.contains(&x.span));
        }
        if marked {
            return Ok(None);
        }
        let k = broadcast::key(f);
        if let Some(cur) = &self.cur_key
            && (*cur == k || broadcast::reaches(self.prog, (c, f), cur))
        {
            return Ok(None);
        }
        // Not where `f`'s proof may rest on the function being proved, through calls, specs or
        // lemmas (proofs that assume each other prove nothing), and only where the application
        // names `f` alone: another declaration of the same symbol has a contract of its own.
        if let Some((_, cur)) = &self.cur_fn
            && (*cur == f.name || self.proof_reaches(f, cur))
        {
            return Ok(None);
        }
        let sig = |g: &Func<'_>| g.params.iter().map(|p| p.1.name()).collect::<Vec<_>>();
        if c.funcs
            .iter()
            .chain(c.overridden.iter())
            .any(|g| !std::ptr::eq(g, f) && g.name == f.name && sig(g) == sig(f))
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
            // the return is keyed by its declaration, as at a call.
            let (rn, rty) = self.keyed_rets(f).remove(0);
            self.env.insert(rn.clone(), Var { ty: rty, t: app.clone(), len: None });
            self.rets = vec![rn];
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

    /// Whether the proof of `g` may rest on a function named `target`, so that it may not
    /// assume `target`'s proof: through the functions its body and modifiers call or name, any
    /// function a pointer may hold, the functions its specs, statement specs and broadcast
    /// lemmas name, the specs of its contract and of every contract it names, and the struct
    /// invariants, transitively. Names are matched alone, over every contract's functions, so
    /// overloads and dispatch can only add paths.
    fn proof_reaches(&self, g: &'p Func<'a>, target: &str) -> bool {
        fn words(t: &str, out: &mut Vec<String>) {
            out.extend(
                t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .filter(|w| !w.is_empty())
                    .map(str::to_string),
            );
        }
        let fns =
            || self.prog.contracts.iter().flat_map(|c| c.funcs.iter().chain(c.overridden.iter()));
        // What every proof may read: the struct invariants, and the functions named other than
        // as a call's callee, which a function pointer may hold.
        let mut common = vec![];
        for specs in self.prog.struct_invs.values() {
            for s in specs {
                words(&s.text, &mut common);
            }
        }
        for f in fns() {
            for s in self.fn_stmts(f) {
                walk::all_stmts(s, &mut |s| {
                    walk::stmt_exprs(s, &mut |e| {
                        let mut callees: FxHashSet<Span> = FxHashSet::default();
                        walk::sub_exprs(e, &mut |x| {
                            if let ExprKind::Call(c, _) = &x.kind {
                                callees.insert(c.peel_parens().span);
                            }
                        });
                        walk::sub_exprs(e, &mut |x| match &x.kind {
                            ExprKind::Ident(i) | ExprKind::Member(_, i)
                                if !callees.contains(&x.span) =>
                            {
                                common.push(i.as_str().to_string())
                            }
                            _ => {}
                        });
                    });
                });
            }
        }
        for c in &self.prog.contracts {
            for sv in &c.state {
                if let Some(init) = sv.init {
                    walk::sub_exprs(init, &mut |x| {
                        if let ExprKind::Ident(i) | ExprKind::Member(_, i) = &x.kind {
                            common.push(i.as_str().to_string());
                        }
                    });
                }
            }
        }
        // The specs of contract `cn` and of the contracts it inherits from.
        let contract_words = |cn: &str, out: &mut Vec<String>| {
            let Some(c) = self.prog.contract(cn) else { return };
            for base in c.lin.iter().filter_map(|b| self.prog.contract(b)).chain([c]) {
                for s in base
                    .invariants
                    .iter()
                    .chain(&base.lock_stable)
                    .chain(&base.call_stable)
                    .chain(&base.lock_expr)
                    .chain(base.read_hooks.iter().map(|h| &h.body))
                {
                    words(&s.text, out);
                }
                for (n, _) in &base.broadcast_use {
                    words(n, out);
                }
            }
        };
        let mut seen_fns: FxHashSet<*const Func<'a>> = FxHashSet::default();
        let mut seen_names: FxHashSet<String> = FxHashSet::default();
        let mut stack: Vec<&'p Func<'a>> = vec![g];
        seen_fns.insert(g);
        let mut names = common;
        while let Some(f) = stack.pop() {
            // Its modifiers' arguments, which run before its body.
            for a in f.item.header.modifiers.iter().flat_map(|m| m.arguments.exprs()) {
                walk::sub_exprs(a, &mut |x| {
                    if let ExprKind::Ident(i) | ExprKind::Member(_, i) = &x.kind {
                        names.push(i.as_str().to_string());
                    }
                });
            }
            // Its body and modifiers, and the statement specs in them.
            let mut spans = vec![f.span];
            for s in self.fn_stmts(f) {
                spans.push(s.span);
                walk::all_stmts(s, &mut |s| {
                    walk::stmt_exprs(s, &mut |e| {
                        walk::sub_exprs(e, &mut |x| {
                            if let ExprKind::Ident(i) | ExprKind::Member(_, i) = &x.kind {
                                names.push(i.as_str().to_string());
                            }
                        })
                    })
                });
            }
            let inside = |sp: &Span| !sp.is_dummy() && spans.iter().any(|s| s.contains(*sp));
            for (sp, specs) in self.prog.stmt_specs.iter().chain(&self.prog.block_tail) {
                if inside(sp) {
                    for (_, s) in specs {
                        words(&s.text, &mut names);
                    }
                }
            }
            for (sp, specs) in &self.prog.absint {
                if inside(sp) {
                    for s in specs {
                        words(&s.text, &mut names);
                    }
                }
            }
            // Its own specs.
            for s in f
                .requires
                .iter()
                .chain(&f.ensures)
                .chain(&f.succeeds)
                .chain(&f.checks)
                .chain(&f.decreases)
                .chain(f.triggers.iter().flatten())
            {
                words(&s.text, &mut names);
            }
            for (_, t) in &f.orphans {
                words(t, &mut names);
            }
            for (n, _) in &f.broadcast_use {
                words(n, &mut names);
            }
            if let Some(b) = f.spec_body {
                walk::sub_exprs(b, &mut |x| {
                    if let ExprKind::Ident(i) | ExprKind::Member(_, i) = &x.kind {
                        names.push(i.as_str().to_string());
                    }
                });
            }
            contract_words(&f.contract, &mut names);
            while let Some(n) = names.pop() {
                if n == target {
                    return true;
                }
                if !seen_names.insert(n.clone()) {
                    continue;
                }
                // A contract's specs and functions, and a group's members.
                if self.prog.contract(&n).is_some() {
                    contract_words(&n, &mut names);
                    if let Some(c) = self.prog.contract(&n) {
                        names.extend(c.funcs.iter().map(|h| h.name.clone()));
                    }
                }
                for c in &self.prog.contracts {
                    for grp in c.groups.iter().filter(|grp| grp.name == n) {
                        for m in &grp.members {
                            words(m, &mut names);
                        }
                    }
                }
                for h in fns().filter(|h| h.name == n) {
                    if seen_fns.insert(h) {
                        stack.push(h);
                    }
                }
            }
        }
        false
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
        if !seen.insert(format!("{}.{}@{:x}", c.name, f.name, std::ptr::from_ref(f.item).addr())) {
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
        let call = sp.expr.peel_parens();
        let ExprKind::Call(callee, _) = &call.kind else {
            return Err((sp.span, "@custom:reveal takes a call of an opaque spec function".into()));
        };
        let name = match &callee.kind {
            ExprKind::Ident(i) => i.as_str().to_string(),
            ExprKind::Member(_, m) => m.as_str().to_string(),
            _ => return Err((sp.span, "unsupported reveal".into())),
        };
        // The application, opaque, and the one declaration its call resolves to.
        let (a, fc, f) = self.resolve_reveal(sp, call.span, &name)?;
        if !f.opaque {
            return Err((
                sp.span,
                format!(
                    "@custom:reveal of `{name}`, which is not an opaque spec function (`@custom:opaque`)"
                ),
            ));
        }
        let Some(body) = f.spec_body else {
            return Err((
                sp.span,
                format!(
                    "@custom:reveal of `{name}`, whose body is not a spec body (a single `return e;` outside `unchecked`)"
                ),
            ));
        };
        let (rec, sites) = self.spec_recursion(fc, f)?;
        match rec {
            Recursion::None => {}
            Recursion::Mutual => {
                return Err((
                    sp.span,
                    format!(
                        "@custom:reveal of `{name}`, which reaches itself through other opaque spec functions: mutual recursion is not supported"
                    ),
                ));
            }
            Recursion::Direct => {
                let Some(dec) = f.decreases.as_ref() else {
                    return Err((
                        sp.span,
                        format!(
                            "@custom:reveal of recursive `{name}` needs a `@custom:decreases` measure on it, so that its definition is well founded"
                        ),
                    ));
                };
                // The measure's obligations, for all arguments: the function is inlined where it
                // calls itself, so it is not verified on its own.
                // The body reads the state where the reveal is written.
                let saved_c = std::mem::replace(&mut self.c, fc);
                let view = Self::storage_view(&self.env);
                let saved_env = std::mem::replace(&mut self.env, view);
                let saved_guard = std::mem::replace(&mut self.guard, "true".into());
                for (n, ty) in self.keyed_params(f) {
                    let v = self.fresh_var(&n, &ty);
                    self.env.insert(n, v);
                }
                let r = self.check_decreases(f, dec, body, &sites);
                self.guard = saved_guard;
                self.env = saved_env;
                self.c = saved_c;
                r?;
            }
        }
        self.reveal = Some(f);
        let b = self.eval_spec(sp.expr);
        self.reveal = None;
        let b = b?;
        // The application lies in its return type's range while the body is evaluated over the
        // integers: they are equal only where the body lies in that range. An unbounded
        // function's application is an integer, equal to the body everywhere.
        let eq = format!("(= {} {})", a.t, b.t);
        match a.ty.range(&b.t).filter(|_| !f.unbounded) {
            Some(r) => self.assume(&format!("(=> {r} {eq})")),
            None => self.assume(&eq),
        }
        Ok(())
    }

    /// Evaluates a reveal's application as specs evaluate any call, and returns it with the one
    /// function declaration its call (at `call`) resolves to. Fails when the call resolves
    /// to no function of the program, or to more than one.
    #[allow(clippy::type_complexity)]
    fn resolve_reveal(
        &mut self,
        sp: &Spec<'a>,
        call: Span,
        name: &str,
    ) -> R<(Val, &'p Contract<'a>, &'p Func<'a>)> {
        let saved = self.call_log.replace(vec![]);
        let a = self.eval_spec(sp.expr);
        let log = std::mem::replace(&mut self.call_log, saved).unwrap_or_default();
        let a = a?;
        let mut hits = log.into_iter().filter(|(s, ..)| *s == call);
        match (hits.next(), hits.next()) {
            (Some((_, c, f)), None) => Ok((a, c, f)),
            (Some((_, c, f)), Some((_, c2, f2))) if std::ptr::eq(f, f2) && std::ptr::eq(c, c2) => {
                Ok((a, c, f))
            }
            (None, _) => Err((
                sp.span,
                format!(
                    "@custom:reveal of `{name}`: the call resolves to no function of the program"
                ),
            )),
            _ => Err((
                sp.span,
                format!(
                    "@custom:reveal of `{name}`: cannot tell which function the call resolves to"
                ),
            )),
        }
    }

    /// The functions spec function `f` (of contract `fc`) applies in its body, as specs evaluate
    /// it: each call with the declaration it resolves to, opaque applications left unrevealed
    /// and the bodies of other spec functions unfolded where specs unfold them.
    #[allow(clippy::type_complexity)]
    fn spec_calls(
        &mut self,
        fc: &'p Contract<'a>,
        f: &'p Func<'a>,
    ) -> R<Vec<(Span, &'p Contract<'a>, &'p Func<'a>)>> {
        let Some(body) = f.spec_body else { return Ok(vec![]) };
        // The body reads the state where it is evaluated from.
        let saved_c = std::mem::replace(&mut self.c, fc);
        let view = Self::storage_view(&self.env);
        let saved_env = std::mem::replace(&mut self.env, view);
        let saved_guard = std::mem::replace(&mut self.guard, "true".into());
        let saved_reveal = self.reveal.take();
        let saved_log = self.call_log.replace(vec![]);
        for (n, ty) in self.keyed_params(f) {
            let v = self.fresh_var(&n, &ty);
            self.env.insert(n, v);
        }
        let r = self.eval_spec(body);
        let log = std::mem::replace(&mut self.call_log, saved_log).unwrap_or_default();
        self.reveal = saved_reveal;
        self.guard = saved_guard;
        self.env = saved_env;
        self.c = saved_c;
        r.map(|_| log)
    }

    /// How opaque spec function `f`'s body reaches `f`, by the declarations its calls resolve
    /// to, and the spans of the calls in its body that resolve to `f` itself. A body that
    /// reaches `f` through another opaque function is `Mutual` whether or not it also calls `f`
    /// directly.
    fn spec_recursion(
        &mut self,
        fc: &'p Contract<'a>,
        f: &'p Func<'a>,
    ) -> R<(Recursion, FxHashSet<Span>)> {
        let direct = self.spec_calls(fc, f)?;
        let sites: FxHashSet<Span> =
            direct.iter().filter(|(_, _, g)| std::ptr::eq(*g, f)).map(|(s, ..)| *s).collect();
        let mut seen: Vec<&'p Func<'a>> = vec![f];
        let mut work: Vec<(&'p Contract<'a>, &'p Func<'a>)> = direct
            .iter()
            .filter(|(_, _, g)| g.opaque && !std::ptr::eq(*g, f))
            .map(|(_, c, g)| (*c, *g))
            .collect();
        while let Some((gc, g)) = work.pop() {
            if seen.iter().any(|x| std::ptr::eq(*x, g)) {
                continue;
            }
            seen.push(g);
            for (_, hc, h) in self.spec_calls(gc, g)? {
                if std::ptr::eq(h, f) {
                    return Ok((Recursion::Mutual, sites));
                }
                if h.opaque {
                    work.push((hc, h));
                }
            }
        }
        let rec = if sites.is_empty() { Recursion::None } else { Recursion::Direct };
        Ok((rec, sites))
    }

    /// The well-foundedness of a recursive opaque spec function: at each application of itself
    /// in its body, under the conditions that guard it there, its measure is `>= 0` and the
    /// measure of the application's arguments is smaller.
    fn check_decreases(
        &mut self,
        f: &'p Func<'a>,
        dec: &'p Spec<'a>,
        body: &'a Expr<'a>,
        sites: &FxHashSet<Span>,
    ) -> R<()> {
        type Site<'a> = (Vec<(&'a Expr<'a>, bool)>, Vec<&'a Expr<'a>>);
        fn collect<'a>(
            rec: &FxHashSet<Span>,
            e: &'a Expr<'a>,
            conds: &[(&'a Expr<'a>, bool)],
            out: &mut Vec<Site<'a>>,
        ) {
            match &e.peel_parens().kind {
                ExprKind::Ternary(c, a, b) => {
                    collect(rec, c, conds, out);
                    let mut t = conds.to_vec();
                    t.push((c, true));
                    collect(rec, a, &t, out);
                    let mut el = conds.to_vec();
                    el.push((c, false));
                    collect(rec, b, &el, out);
                }
                ExprKind::Binary(l, op, r) if matches!(op.kind, BinOpKind::And | BinOpKind::Or) => {
                    collect(rec, l, conds, out);
                    let mut c2 = conds.to_vec();
                    c2.push((l, op.kind == BinOpKind::And));
                    collect(rec, r, &c2, out);
                }
                ExprKind::Call(callee, args) => {
                    // A call that resolves to the function itself (see `spec_recursion`).
                    if rec.contains(&e.peel_parens().span) {
                        out.push((conds.to_vec(), args.exprs().collect()));
                    }
                    collect(rec, callee, conds, out);
                    for a in args.exprs() {
                        collect(rec, a, conds, out);
                    }
                }
                _ => walk::sub_exprs_direct(e, &mut |x| collect(rec, x, conds, out)),
            }
        }
        let mut found = vec![];
        collect(sites, body, &[], &mut found);
        // Every recursive application must be one whose guarding conditions are known.
        if found.len() != sites.len() {
            return Err((
                dec.span,
                format!(
                    "cannot find every recursive application of `{}` in its body for its measure",
                    f.name
                ),
            ));
        }
        let sites = found;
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
            for ((n, ty), v) in self.keyed_params(f).iter().zip(vals) {
                let v = Self::bind_as(ty, &v, dec.span)?;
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
        let mut site = if cond == "true" {
            self.guard.clone()
        } else {
            format!("(and {} {cond})", self.guard)
        };
        // Past the function's `@custom:succeeds-to-here` statement a revert breaks no promise.
        if !self.live_marks.is_empty() {
            let reached = self.env.get(REACHED).map_or("false".to_string(), |v| v.t.clone());
            if reached == "true" {
                return;
            }
            site = format!("(and {site} (not {reached}))");
        }
        self.revert_sites.push(site);
    }

    /// Whether `f`'s own body carries a `@custom:succeeds-to-here` statement: its succeeds-if
    /// then says nothing of the rest of the call, so no caller takes it for the whole call.
    fn has_mark(&self, f: &Func<'a>) -> bool {
        self.prog.succeeds_mark(f).is_some()
    }

    /// The `@custom:succeeds-to-here` statement of `f`'s own body, checked to be one, outside
    /// loops, in a function with a succeeds-if that no `@custom:use` runs.
    fn own_marks(&self, f: &'p Func<'a>) -> R<FxHashSet<Span>> {
        let marks = &self.prog.succeeds_marks;
        let mut own = FxHashSet::default();
        let mut in_loop = None;
        if marks.is_empty() {
            return Ok(own);
        }
        for s in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |x| {
                if marks.contains(&x.span) {
                    own.insert(x.span);
                }
                if matches!(
                    x.kind,
                    StmtKind::For { .. } | StmtKind::While(..) | StmtKind::DoWhile(..)
                ) {
                    walk::sub_stmts(x, &mut |b| {
                        walk::all_stmts(b, &mut |y| {
                            if marks.contains(&y.span) {
                                in_loop.get_or_insert(y.span);
                            }
                        })
                    });
                }
            });
        }
        if let Some(sp) = in_loop {
            return Err((sp, "@custom:succeeds-to-here inside a loop is not supported".into()));
        }
        if own.len() > 1 {
            let sp = *own.iter().min_by_key(|s| s.lo()).unwrap();
            return Err((sp, "a function takes at most one @custom:succeeds-to-here".into()));
        }
        if let Some(sp) = own.iter().next() {
            if f.succeeds.is_empty() {
                return Err((*sp, "@custom:succeeds-to-here needs a @custom:succeeds-if".into()));
            }
            if f.ghost_fn {
                return Err((
                    *sp,
                    "@custom:succeeds-to-here in a function `@custom:use` runs, which must return"
                        .into(),
                ));
            }
        }
        Ok(own)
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
        let shared = self.shared_by_name(self.c);
        if let Some(why) = self.prog.refused_fn(f).cloned().or(shared) {
            let span = f.item.header.name.map_or(f.item.header.span, |n| n.span);
            return FnReport {
                name: format!("{}.{}", self.c.name, f.name),
                checks: 0,
                fails: vec![],
                unsupported: Some((span, why)),
                warnings: vec![],
                inferred: vec![],
                loop_heads: vec![],
            };
        }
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
        let span = f.item.header.name.map_or(f.item.header.span, |n| n.span);
        r = r.and(self.solver_error(span));
        self.smt.send("(pop 1)\n");
        self.smt.clear_error();
        if let Some(e) = self.unresolved.take() {
            r = r.and(Err(e));
        }
        let escaped = self.mem_escape_exit(f);
        r = r.and(escaped);
        FnReport {
            name: format!("{}.{}", self.c.name, f.name),
            checks: self.checks,
            fails: std::mem::take(&mut self.fails),
            unsupported: r.err(),
            warnings: std::mem::take(&mut self.warnings),
            inferred: std::mem::take(&mut self.inferred),
            loop_heads: std::mem::take(&mut self.loop_heads),
        }
    }

    /// The refusal of the function whose scope is open when the solver rejected a command of
    /// it, or of the contract's declarations before it, even with no query after it: what the
    /// solver holds is then not the encoding meant, so nothing proved under it counts.
    fn solver_error(&mut self, span: Span) -> R<()> {
        match self.smt.sync_error() {
            Some(e) => Err((span, format!("the solver rejected a command of this encoding: {e}"))),
            None => Ok(()),
        }
    }

    /// Open the solver scope of `f` and reset the per-function state; returns where the
    /// scope's transcript starts.
    fn begin_fn(&mut self, f: &'p Func<'a>) -> usize {
        self.smt.send(&format!("(push 1)\n; ===== {}.{}\n", self.c.name, f.name));
        let at = self.smt.transcript_len();
        self.clear_scope();
        self.fails.clear();
        self.warnings.clear();
        self.zero_checked.clear();
        self.mem_escape_err = None;
        self.cur_fn = Some((f.contract.clone(), f.name.clone()));
        self.cur_fn_span = Some(f.span);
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
        self.loop_heads.clear();
        self.failed_goals.clear();
        at
    }

    fn init_env(&mut self, ctor: bool) -> R<()> {
        self.halt_ok = false;
        self.mem_escape = None;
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
                self.cex_terms.push((crate::hir::Names::display(&sv.name).into(), v.t.clone()));
            }
            self.env.insert(sv.name.clone(), v);
        }
        self.init_lib_transient();
        Ok(())
    }

    fn verify_fn_inner(&mut self, f: &'p Func<'a>) -> R<()> {
        if let Some((sp, t)) = f.orphans.first() {
            return Err((
                *sp,
                format!(
                    "spec comment `{t}` is attached to no statement: only @custom:assert and @custom:assume may end a block; put a statement after it"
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
        self.in_ctor = ctor;
        self.init_env(ctor)?;
        self.halt_ok = !ctor && f.item.header.visibility() == Some(ast::Visibility::External);
        self.rets = self.ret_keys(f);
        if f.ensures.iter().any(|en| rd_mentioned(&en.text)) {
            self.rd_start();
        }
        let c = self.c;
        if ctor {
            // State initializers run in the contract's scope, before the constructor: none of
            // its parameters is visible to them.
            self.cd_params.clear();
            self.frame_names.clear();
            for sv in c.state.iter().filter(|s| !s.constant) {
                if let Some(init) = sv.init {
                    let v = self.eval(init)?;
                    self.env.insert(sv.name.clone(), Var { ty: sv.ty.clone(), t: v.t, len: v.len });
                }
            }
        }
        for ((n, ty), (shown, _)) in self.keyed_params(f).iter().zip(&f.params) {
            let v = self.fresh_var(n, ty);
            if ty.bounds().is_some() || matches!(ty, Ty::Bool) {
                self.cex_terms.push((shown.clone(), v.t.clone()));
            }
            self.shadow(n);
            self.env.insert(n.clone(), v);
        }
        for (n, ty) in &self.keyed_rets(f) {
            let z = self.zero_var(ty);
            self.shadow(n);
            self.env.insert(n.clone(), z);
        }
        for (p, k) in f.item.header.returns().iter().zip(self.ret_keys(f)) {
            if p.data_location == Some(ast::DataLocation::Storage) {
                self.slocals.insert(k);
            }
        }
        (self.cd_params, self.frame_names) = self.frame_of(f.item);
        if ctor {
            // Solidity order: every base constructor's arguments are evaluated first, from the
            // most derived constructor down (a base constructor's modifier list can pass arguments
            // to its own bases, evaluated with its parameters bound), then bodies run base-first.
            let mut argvals: FxHashMap<String, (Vec<Val>, Option<&'a ast::CallArgs<'a>>)> =
                FxHashMap::default();
            {
                let mut sources: ModifierSources<'a> = vec![(&f.item.header.modifiers[..], vec![])];
                // Arguments in the inheritance list are evaluated in the contract's scope, where no
                // constructor parameter is visible.
                let outer = self.split_locals();
                for (bn, a) in &c.base_args {
                    if !argvals.contains_key(bn) {
                        let vals = a.exprs().map(|x| self.eval(x)).collect::<R<Vec<_>>>()?;
                        argvals.insert(bn.clone(), (vals, Some(*a)));
                    }
                }
                self.restore_locals(outer);
                for (bn, bf) in c.base_ctors.iter().rev() {
                    let mut found = argvals.contains_key(bn);
                    if !found {
                        for (si, (mods, scope)) in sources.iter().enumerate() {
                            if let Some(m) = mods.iter().find(|m| m.name.last().as_str() == bn) {
                                // A base constructor's modifier list sees its own parameters,
                                // not the most derived constructor's.
                                let outer = (si > 0).then(|| self.split_locals());
                                for (n, ty, v) in scope {
                                    self.shadow(n);
                                    self.bind(n, ty.clone(), v.clone());
                                }
                                let vals = m
                                    .arguments
                                    .exprs()
                                    .map(|x| self.eval(x))
                                    .collect::<R<Vec<_>>>();
                                if let Some(outer) = outer {
                                    self.split_locals();
                                    self.restore_locals(outer);
                                }
                                argvals.insert(bn.clone(), (vals?, Some(&m.arguments)));
                                found = true;
                                break;
                            }
                        }
                    }
                    if !found && bf.header.parameters.is_empty() {
                        argvals.insert(bn.clone(), (vec![], None));
                    }
                    if let Some((vals, args)) = argvals.get(bn) {
                        let vals = match args {
                            Some(args) => order_named_call_args(
                                &bf.header.parameters,
                                args,
                                0,
                                vals.clone(),
                                bn,
                                bf.header.span,
                            )?,
                            None => vals.clone(),
                        };
                        let scope = bf
                            .header
                            .parameters
                            .iter()
                            .zip(vals.iter())
                            .map(|(p, v)| {
                                (
                                    p.name
                                        .map(|n| self.decl_key(n.as_str(), n.span))
                                        .unwrap_or_default(),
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
                // A base constructor runs as part of this one: one that reaches an ambiguous
                // struct name is no more verifiable here than on its own.
                if let Some(why) = self.prog.refused_item(bf) {
                    return Err((bf.header.span, why.clone()));
                }
                let vals = match argvals.get(bn) {
                    Some((v, args)) if v.len() == bf.header.parameters.len() => match args {
                        Some(args) => order_named_call_args(
                            &bf.header.parameters,
                            args,
                            0,
                            v.clone(),
                            bn,
                            bf.header.span,
                        )?,
                        None => v.clone(),
                    },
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
                // A base constructor's own modifiers run around its body, as a function's do
                // (resolved in this contract, where they may be overridden): through its
                // function, which the base contract lists.
                let modified = bf
                    .header
                    .modifiers
                    .iter()
                    .find(|m| !c.lin.iter().any(|b| b == m.name.last().as_str()));
                let bfunc = match modified {
                    None => None,
                    Some(m) => Some(
                        self.prog
                            .contract(bn)
                            .and_then(|bc| bc.funcs.iter().find(|g| std::ptr::eq(g.item, *bf)))
                            .ok_or((
                                bf.header.span,
                                format!(
                                    "modifier `{}` on base constructor {bn}: the constructor is not found",
                                    m.name.last()
                                ),
                            ))?,
                    ),
                };
                // The base constructor's body sees its own parameters and the state, not the
                // most derived constructor's names.
                let outer = self.split_locals();
                for (p, v) in bf.header.parameters.iter().zip(vals) {
                    let n = p.name.map(|n| self.decl_key(n.as_str(), n.span)).unwrap_or_default();
                    let ty = self.ty_of_decl(&p.ty);
                    self.shadow(&n);
                    self.bind(&n, ty, v);
                }
                if let Some(b) = &bf.body {
                    // the base constructor's own names; its parameters are never calldata
                    let (_, names) = self.frame_of(bf);
                    let saved_cd = std::mem::take(&mut self.cd_params);
                    let saved_names = std::mem::replace(&mut self.frame_names, names);
                    self.frames.push(Frame { rets: vec![], exits: vec![] });
                    let outer = std::mem::take(&mut self.decl_scopes);
                    let r = match bfunc {
                        Some(g) => self.exec_fn_body(g, 0),
                        None => self.exec_block_stmts(b),
                    };
                    self.decl_scopes = outer;
                    self.cd_params = saved_cd;
                    self.frame_names = saved_names;
                    r?;
                    let fr = self.frames.pop().unwrap();
                    let mut st = fr.exits;
                    st.push((self.guard.clone(), self.env.clone()));
                    let (g, e) = self.merge(st);
                    self.guard = g;
                    self.env = e;
                }
                self.split_locals();
                self.restore_locals(outer);
            }
        } else if f.is_entry() || !f.has_contract() {
            // An internal function without its own contract is inlined at every call site, which
            // is where it is really checked; its standalone run starts from a state satisfying the
            // invariants, so it does not report invariant failures no caller can produce.
            for inv in &c.invariants {
                let v = self.eval_state_spec(inv.expr)?;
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
        // running the callee (non-payable entry points revert on value).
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
                // the balance credited is a word, as every balance is
                let held = format!("(select {} {})", bal.t, this.t);
                if self.bound.is_empty() {
                    self.smt.send(&format!("(assert {})\n", Ty::Uint(256).range(&held).unwrap()));
                }
                let nb = format!(
                    "(store {b} {t} (+ (select {b} {t}) {v}))",
                    b = bal.t,
                    t = this.t,
                    v = val.t
                );
                self.bind("__balance", bal.ty.clone(), Self::val(bal.ty, nb));
            } else {
                self.assume(&format!("(= {} 0)", val.t));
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
            let c = self.c;
            let (rec, sites) = self.spec_recursion(c, f)?;
            if matches!(rec, Recursion::Mutual) {
                return Err((
                    dec.span,
                    format!(
                        "`{}` reaches itself through other opaque spec functions: mutual recursion is not supported",
                        f.name
                    ),
                ));
            }
            self.check_decreases(f, dec, body, &sites)?;
        }
        self.live_marks = self.own_marks(f)?;
        if !self.live_marks.is_empty() {
            self.env.insert(REACHED.into(), Self::val(Ty::Bool, "false"));
        }
        self.frames.push(Frame { rets: self.keyed_rets(f), exits: vec![] });
        self.exec_fn_body(f, 0)?;
        let fr = self.frames.pop().unwrap();
        let mut states = fr.exits;
        states.push((self.guard.clone(), self.env.clone()));
        let (g, e) = self.merge(states);
        self.guard = g;
        self.env = e;
        for (n, _) in &self.keyed_rets(f) {
            self.check_raw_enum(n, f.item.header.span)?;
        }
        if self.guard == "false" || {
            // satisfiable as a rule, which a solver may not show under quantified assumptions:
            // a bounded query of z3 alone, whose unknown means no warning.
            self.smt.role = Some(Role::Advisory);
            let ms = self.smt.timeout_ms().min(2_000);
            matches!(self.smt.check_quick(&self.guard.clone(), "false", ms), Res::Unsat)
        } {
            self.warn("no execution of this function can return normally (contradictory requires/invariants, or it always reverts); its postconditions hold vacuously".into(), None);
        }
        // succeeds_if P: every pre-state satisfying the entry facts and P reaches a normal return,
        // i.e. (entry guard and P) implies the merged guard of the normal exits.
        let _ = &entry_guard;
        if !self.live_marks.is_empty() {
            // A normal return that never passed the statement breaks the promise too.
            let reached = self.env.get(REACHED).map_or("false".to_string(), |v| v.t.clone());
            if reached != "true" && self.guard != "false" {
                self.revert_sites.push(format!("(and {} (not {reached}))", self.guard));
            }
            self.live_marks.clear();
        }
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
        let exit_env = self.env.clone();
        self.spec_exit_env(f);
        self.rd_spec = RdSpec::Own;
        for en in &f.ensures {
            let v = self.eval_spec(en.expr);
            let v = match v {
                Ok(v) => v,
                Err(e) => {
                    self.rd_spec = RdSpec::Off;
                    return Err(e);
                }
            };
            self.check(&v.t, "postcondition not satisfied", en.span, Some(en));
        }
        self.rd_spec = RdSpec::Off;
        self.env = exit_env;
        if ctor && !self.ctor_probe.is_empty() {
            self.probe_ctor_fixed();
        }
        if f.is_entry() {
            let kind = if ctor {
                "contract invariant not established by constructor"
            } else {
                "contract invariant not preserved"
            };
            let mut items = vec![];
            for inv in &c.invariants {
                items.push((self.eval_state_spec(inv.expr)?.t, inv));
            }
            self.check_invs(items, kind, f.item.header.span);
            if !ctor && !c.call_stable.is_empty() {
                for rel in &c.call_stable {
                    let v = self.eval_call_stable(rel.expr)?;
                    self.check(
                        &v.t,
                        "call-stable relation not kept from entry to exit",
                        f.item.header.span,
                        Some(rel),
                    );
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
                if !trans.iter().any(|(n, _)| inv.text.contains(crate::hir::Names::display(n))) {
                    continue;
                }
                let saved = self.env.clone();
                self.env = Self::storage_view(&saved);
                for (n, ty) in &trans {
                    let z = self.zero_var(ty);
                    self.env.insert(n.clone(), z);
                }
                let v = self.eval_state_spec(inv.expr);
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

    /// The environment `f`'s postconditions read once it returns: a value parameter is what the
    /// caller passed (as callers assume it of their arguments, however the body reassigned it),
    /// and a state variable a body local shadows is the state again. Memory and storage
    /// reference parameters keep their final contents, which `old` tells from the initial ones.
    fn spec_exit_env(&mut self, f: &'p Func<'a>) {
        let old = self.old.clone().unwrap_or_default();
        let keyed = self.keyed_params(f);
        for (p, (n, ty)) in f.item.header.parameters.iter().zip(&keyed) {
            if !Self::writes_back(p, ty)
                && let Some(v) = old.get(n)
            {
                self.env.insert(n.clone(), v.clone());
            }
        }
        let rets = self.keyed_rets(f);
        let held: Vec<String> = self
            .env
            .keys()
            .filter_map(|k| k.strip_prefix("@st."))
            .filter(|n| !keyed.iter().chain(&rets).any(|(m, _)| m == n))
            .map(str::to_string)
            .collect();
        for n in held {
            let v = self.env.remove(&Self::st_key(&n)).unwrap();
            self.env.insert(n, v);
        }
    }

    /// Runs `f`'s body from its modifier `mi` on, in a scope stack of its own: the blocks of
    /// an inlined callee or a modifier's `_` never put back or drop the caller's names.
    fn exec_fn_body(&mut self, f: &'p Func<'a>, mi: usize) -> R<()> {
        let outer = std::mem::take(&mut self.decl_scopes);
        if mi == 0 {
            self.ret_ptr_stash.push(None);
        }
        let r = self.exec_fn_body_inner(f, mi);
        // Once every modifier has ended, the storage returns the body bound (and a modifier's
        // `_` held apart) are the call's, which its caller reads.
        if mi == 0
            && let Some(Some(rets)) = self.ret_ptr_stash.pop()
        {
            for (n, sl, al, ae) in rets {
                if sl {
                    self.slocals.insert(n.clone());
                }
                if let Some(a) = al {
                    self.aliases.insert(n.clone(), a);
                }
                if let Some(e) = ae {
                    self.alias_env.insert(n, e);
                }
            }
        }
        self.decl_scopes = outer;
        r
    }

    fn exec_fn_body_inner(&mut self, f: &'p Func<'a>, mi: usize) -> R<()> {
        // Every body that runs, the function's own and each inlined callee's, must not reach an
        // ambiguous struct name (see `prog::Program::refused_fns`).
        if mi == 0
            && let Some(why) = self.prog.refused_fn(f)
        {
            return Err((f.item.header.span, why.clone()));
        }
        let rename = if mi == 0 {
            let rename = crate::memalias::must_alias(self.prog, self.c, f);
            self.mem_rename.extend(rename.iter().map(|(k, v)| (k.clone(), v.clone())));
            self.mem_alias_check(f, &rename)?;
            self.bytes_share_check(f)?;
            if self.depth == 0 {
                self.mem_havoc_ok = self.mem_havoc_fn_ok(f);
                self.mem_havoc = None;
            }
            rename
        } else {
            FxHashMap::default()
        };
        let mods: Vec<&'a ast::Modifier<'a>> = f
            .item
            .header
            .modifiers
            .iter()
            .filter(|m| {
                self.prog.mod_scope(self.c, f).modifiers.contains_key(m.name.last().as_str())
            })
            .collect();
        if mi == 0 {
            // Memory structs and arrays are values here: refuse writes through shared ones.
            self.mem_shared = crate::memalias::check(
                self.prog,
                self.c,
                f,
                self.depth == 0 && f.is_entry(),
                rename,
            )?;
        }
        if mi < mods.len() {
            let m = mods[mi];
            let mdef = self.prog.mod_scope(self.c, f).modifiers[m.name.last().as_str()];
            if let Some(why) = self.prog.refused_item(mdef) {
                return Err((mdef.header.span, why.clone()));
            }
            let args: Vec<&'a Expr<'a>> = m.arguments.exprs().collect();
            // Arguments are evaluated in the function's scope; the modifier body then runs in a
            // scope of its own (its parameters and locals never shadow the function's).
            let mut vals = vec![];
            for a in args {
                vals.push(self.eval(a)?);
            }
            let vals = match &m.arguments.kind {
                ast::CallArgsKind::Named(_) => {
                    let params = self
                        .prog
                        .names
                        .as_ref()
                        .and_then(|ns| ns.modifier_params(m.span()))
                        .ok_or((
                            m.arguments.span,
                            format!(
                                "named arguments for modifier `{}` need the compiler's resolution of the modifier",
                                m.name.last()
                            ),
                        ))?;
                    order_named_params(
                        params,
                        &m.arguments,
                        0,
                        vals,
                        m.name.last().as_str(),
                        m.arguments.span,
                    )?
                }
                _ => vals,
            };
            let fn_locals = self.split_locals();
            for (n, v) in self.hdr_keys(&mdef.header.parameters).into_iter().zip(vals) {
                self.shadow(&n);
                self.env.insert(n, v);
            }
            self.ph.push(Ph { f, next: mi + 1, entry: fn_locals.clone(), cur: fn_locals, runs: 0 });
            if let Some(b) = &mdef.body {
                // The modifier's names may shadow the function's or state; its body (and the
                // function's under `_`) counts no name as calldata.
                let (_, names) = self.frame_of(mdef);
                let saved_cd = std::mem::take(&mut self.cd_params);
                let mut all = self.frame_names.clone();
                all.extend(names);
                let saved_names = std::mem::replace(&mut self.frame_names, all);
                self.cur.push(String::new());
                let r = self.exec_block_stmts(b);
                self.cur.pop();
                self.cd_params = saved_cd;
                self.frame_names = saved_names;
                r?;
            }
            let fn_locals = self.ph.pop().unwrap().cur;
            self.split_locals();
            self.restore_locals(fn_locals);
            return Ok(());
        }
        if let Some(b) = &f.item.body {
            for ck in &f.checks {
                self.runtime_check(ck)?;
            }
            self.cur.push(f.contract.clone());
            let r = self.exec_block_stmts(b);
            self.cur.pop();
            r?;
        }
        Ok(())
    }

    /// `super.name(args)` from a function defined in the contract on top of `cur`: the nearest
    /// definition before it in the running contract's linearization. The compiler resolves
    /// `super` in the declaring contract's own linearization, which is not what runs in a
    /// derived contract, so its answer (for the callee at `callee`) only says which overload:
    /// the nearest definition with that overload's parameter types is what runs, as solc
    /// resolves a super call by name and parameter types in the most derived contract.
    fn super_target(&self, name: &str, args: &[Val], callee: Span) -> Option<&'p Func<'a>> {
        let c = self.c;
        let from = self.cur.last()?;
        let pos = |n: &str| c.lin.iter().position(|x| x == n);
        let here = pos(from)?;
        let all: Vec<&'p Func<'a>> = c
            .funcs
            .iter()
            .chain(c.overridden.iter())
            .filter(|f| f.name == name && f.params.len() == args.len())
            .collect();
        let resolved = self.same_overload(&all, callee).filter(|v| !v.is_empty());
        let pool = resolved.as_ref().unwrap_or(&all);
        let best = pool.iter().filter_map(|f| pos(&f.contract).filter(|p| *p < here)).max()?;
        let cands: Vec<&'p Func<'a>> =
            pool.iter().copied().filter(|f| pos(&f.contract) == Some(best)).collect();
        if resolved.is_some() {
            // One contract defines one function of a name and parameter types.
            return match cands[..] {
                [f] => Some(f),
                _ => None,
            };
        }
        pick_in(cands, args)
    }

    // ---------------------------------------------------------------- statements
    fn exec_block(&mut self, b: &'a ast::Block<'a>) -> R<()> {
        // The names this block declares go out of scope at its end: each names again what it
        // named before (a shadowed storage pointer, or nothing), so a storage pointer of an
        // inner block never stands for a later memory local of its name.
        self.decl_scopes.push(vec![]);
        let r = self.exec_block_stmts(b);
        self.end_scope();
        r
    }

    /// Before a declaration of `n`: a state variable of its name is held apart while the
    /// declaration is in scope (see `shadow`), and in the innermost scope, what `n` stands for
    /// now (an outer local's value, a storage pointer, or nothing), the first time this scope
    /// declares it.
    fn note_decl(&mut self, _n: &str, k: &str) {
        // Every map is keyed by `k`: the name in name mode, the declaration in HIR mode (where
        // no local shares its key with state or another local, so nothing is shadowed).
        let n = k;
        let stashed = self.shadow(n);
        let Some(top) = self.decl_scopes.last() else { return };
        if top.iter().any(|e| e.name == n) {
            return;
        }
        let e = Decl {
            name: n.to_string(),
            key: k.to_string(),
            slocal: self.slocals.contains(k),
            alias: self.aliases.get(k).copied(),
            alias_env: self.alias_env.get(k).cloned(),
            val: if stashed { None } else { self.env.get(n).cloned() },
            stashed,
            calldata: self.cd_params.contains(n),
        };
        self.decl_scopes.last_mut().unwrap().push(e);
    }

    /// The innermost scope ends: each name it declared stands again for what it stood for
    /// before, so an outer local, storage pointer or state variable of that name is seen again.
    fn end_scope(&mut self) {
        for d in self.decl_scopes.pop().unwrap_or_default().into_iter().rev() {
            Self::undo_decl(&mut self.env, &d);
            let (n, k) = (d.name, d.key);
            if d.slocal {
                self.slocals.insert(k.clone());
            } else {
                self.slocals.remove(&k);
            }
            if d.calldata {
                self.cd_params.insert(n.clone());
            } else {
                self.cd_params.remove(&n);
            }
            match d.alias {
                Some(a) => self.aliases.insert(k.clone(), a),
                None => self.aliases.remove(&k),
            };
            match d.alias_env {
                Some(e) => self.alias_env.insert(k, e),
                None => self.alias_env.remove(&k),
            };
        }
    }

    /// Puts back in `env` what the name of declaration `d` stood for before it.
    fn undo_decl(env: &mut Env, d: &Decl<'a>) {
        if d.stashed {
            env.remove(&d.name);
            if let Some(v) = env.remove(&Self::st_key(&d.name)) {
                env.insert(d.name.clone(), v);
            }
            return;
        }
        match &d.val {
            Some(v) => env.insert(d.name.clone(), v.clone()),
            None => env.remove(&d.name),
        };
    }

    /// The environment as it is once the scopes opened above `depth` end: what a `return`,
    /// `break` or `continue` carries out of the blocks it leaves.
    fn unwound(&self, depth: usize) -> Env {
        let mut env = self.env.clone();
        for scope in self.decl_scopes.iter().skip(depth).rev() {
            for d in scope.iter().rev() {
                Self::undo_decl(&mut env, d);
            }
        }
        env
    }

    /// The key of the variable that identifier `id` names, in the maps of storage pointers
    /// (`aliases`, `alias_env`, `slocals`): for a local, its name and declaration as the
    /// compiler resolves it (see `crate::hir`), so a local of another scope or function never
    /// answers for it; for state, a constant, or any name of a program without the compiler's
    /// names, the name.
    fn key(&self, id: &Ident) -> String {
        self.key_at(id.as_str(), id.span)
    }

    /// `key` of the identifier `name` written at `span` (in code, or in a spec).
    fn key_at(&self, name: &str, span: Span) -> String {
        // A quantifier's (or a broadcast lemma's) binder is its name.
        if self.bound.iter().any(|b| b == name) {
            return name.to_string();
        }
        let Some(names) = &self.prog.names else { return name.to_string() };
        if let Some(k) = self.resolve_at(names, name, span) {
            return k;
        }
        // Code the compiler did not resolve to a variable, while a local of that name is
        // bound: which one it means would be a guess (it never reads state of the name, which
        // the compiler resolves).
        if !self.spec && self.env.keys().any(|k| k != name && crate::hir::Names::display(k) == name)
        {
            self.unresolved.borrow_mut().get_or_insert_with(|| {
                (span, format!("cannot tell which variable `{name}` names here"))
            });
        }
        // Not a local the compiler resolved (a builtin, a function, a binder, a name of the
        // spec language): no storage pointer of the name may then be in scope, which would
        // leave which one it means to a guess.
        let live = |k: &String| crate::hir::Names::name_of(k) == name;
        if (self.aliases.keys().any(live) || self.slocals.iter().any(live))
            && !self.bound.iter().any(|b| b == name)
        {
            self.unresolved.borrow_mut().get_or_insert_with(|| {
                (span, format!("cannot tell which storage pointer `{name}` names here"))
            });
        }
        name.to_string()
    }

    /// The function among `funcs` that a call of `n` with arguments `vals`, whose callee is
    /// at `callee`, runs: the overload the compiler's type checker selects (see `crate::hir`),
    /// as `funcs` holds it after overriding (the function of its name and parameter types).
    /// Without the compiler's answer, the overload the argument values select (`pick`).
    /// Whether a call of `n`, the name of one of Solidity's global functions, means the global:
    /// only where the code declares nothing of the name (`Program::global`). Where it does, the
    /// call means a declaration the compiler resolves it to (a function, a struct constructor) or,
    /// where the only declaration is out of scope, the global; which one is not told from what
    /// the verifier knows of the call, so a call of such a name that resolves to no function of
    /// the code is refused (see the call dispatch).
    fn calls_global(&self, n: &str) -> bool {
        self.prog.global(n)
    }

    fn pick_resolved<'q>(
        &self,
        funcs: &'q [Func<'a>],
        n: &str,
        vals: &[Val],
        callee: Span,
    ) -> Option<&'q Func<'a>> {
        if let Some(names) = &self.prog.names
            && let Some(sig) = names.callee(callee).and_then(|c| names.sig(c.item))
        {
            let mut m = funcs.iter().filter(|f| {
                f.name == n && f.params.len() == vals.len() && names.sig(f.span) == Some(sig)
            });
            if let (Some(f), None) = (m.next(), m.next()) {
                return Some(f);
            }
        }
        pick(funcs, n, vals)
    }

    /// The function a call `B.f(..)` with callee at `callee` runs, when `B` is a contract the
    /// running contract inherits (not a library or an interface) and the compiler resolves the
    /// callee to a function `B` defines or inherits: that function itself, overridden or not
    /// (see `crate::hir`). None otherwise, and for a name a local or state variable takes.
    fn base_call_target(&self, callee: Span, b: &str) -> Option<&'p Func<'a>> {
        let names = self.prog.names.as_ref()?;
        let item = names.callee(callee)?.item;
        let c = self.c;
        if self.bound_name(b) || !c.lin.iter().any(|x| x == b) {
            return None;
        }
        let base = self.prog.contract(b)?;
        if base.kind != ast::ContractKind::Contract
            && base.kind != ast::ContractKind::AbstractContract
        {
            return None;
        }
        // `B.f` names the last definition in B's linearization, which may be one B inherits.
        c.funcs
            .iter()
            .chain(c.overridden.iter())
            .find(|f| !item.is_dummy() && f.span == item && base.lin.contains(&f.contract))
    }

    /// The overload the type checker resolves the callee at `callee` to, among `cands`
    /// (functions of the callee's name and arity): those with the resolved function's parameter
    /// types, as the compiler prints them. A function and every override of it have the same
    /// parameter types and two overloads never do, so this keeps the overload whichever of its
    /// overrides runs. None, to decide as without the compiler, when it has no answer, or when
    /// a candidate's types differ from it only in data locations: that may be an override (an
    /// external function overridden as public) as well as another overload.
    fn same_overload<'q>(&self, cands: &[&'q Func<'a>], callee: Span) -> Option<Vec<&'q Func<'a>>> {
        let names = self.prog.names.as_ref()?;
        let want = names.sig(names.callee(callee)?.item)?;
        let mut out = vec![];
        for f in cands {
            let have = names.sig(f.span)?;
            if have == want {
                out.push(*f);
            } else if loose_sig(have) == loose_sig(want) {
                return None;
            }
        }
        Some(out)
    }

    /// For write effects: those of `cands` that may be the overload the callee at `callee`
    /// resolves to (its parameter types, up to data locations), or all of them when the
    /// compiler has no answer. A candidate whose types the compiler did not give counts.
    fn may_be_overload<'q>(&self, cands: Vec<&'q Func<'a>>, callee: Span) -> Vec<&'q Func<'a>> {
        let Some(names) = &self.prog.names else { return cands };
        let Some(want) = names.callee(callee).and_then(|c| names.sig(c.item)) else {
            return cands;
        };
        let want = loose_sig(want);
        let kept: Vec<&'q Func<'a>> = cands
            .iter()
            .copied()
            .filter(|f| names.sig(f.span).is_none_or(|s| loose_sig(s) == want))
            .collect();
        // None of them: execution then decides as without the compiler, among all of them.
        if kept.is_empty() { cands } else { kept }
    }

    /// The function a member call whose callee is at `callee` runs when the type checker
    /// resolves it to a library function, or with `attached` to a library or free function
    /// that `using for` attaches to the receiver: that function (library functions are never
    /// overridden), with the library (or the free functions) that declares it. None when the
    /// compiler has no such answer or it maps to no one function of the program.
    fn resolved_lib_fn(
        &self,
        callee: Span,
        attached: bool,
    ) -> Option<(&'p Contract<'a>, &'p Func<'a>)> {
        let r = self.prog.names.as_ref()?.callee(callee)?;
        if r.attached != attached || r.item.is_dummy() {
            return None;
        }
        let prog: &'p Program<'a> = self.prog;
        let mut found = prog
            .contracts
            .iter()
            .filter(|l| l.kind == ast::ContractKind::Library && (attached || l.name != FREE))
            .flat_map(|l| {
                l.funcs
                    .iter()
                    .filter(|f| f.span == r.item && !f.item.kind.is_modifier())
                    .map(move |f| (l, f))
            });
        match (found.next(), found.next()) {
            (Some(x), None) => Some(x),
            _ => None,
        }
    }

    /// The function a high-level call of `m` with `n` arguments on a contract of type `cn`
    /// declares (whose specs, mutability and returns the call takes), the callee being at
    /// `callee`. With the compiler's names, among several of that name and arity, the one of
    /// the overload the type checker resolves (an error when that is not one); otherwise the
    /// first of the name and arity.
    fn external_target(
        &self,
        cn: &str,
        m: &str,
        n: usize,
        callee: Span,
        span: Span,
    ) -> R<Option<&'p Func<'a>>> {
        let prog: &'p Program<'a> = self.prog;
        let Some(c) = prog.contract(cn) else { return Ok(None) };
        let cands: Vec<&'p Func<'a>> =
            c.funcs.iter().filter(|f| f.name == m && f.params.len() == n).collect();
        let Some(names) = &self.prog.names else { return Ok(cands.first().copied()) };
        if cands.len() <= 1 {
            return Ok(cands.first().copied());
        }
        let item = names.callee(callee).map(|r| r.item).filter(|s| !s.is_dummy());
        let at_item = |fs: &[&'p Func<'a>]| fs.iter().copied().find(|f| Some(f.span) == item);
        // Of the resolved overload's declarations (several when interfaces several files
        // declare alike are one, with the members of each), the resolved one, else the first:
        // all have its parameter types.
        if let Some(v) = self.same_overload(&cands, callee)
            && let Some(f) = at_item(&v).or(v.first().copied())
        {
            return Ok(Some(f));
        }
        if let Some(f) = at_item(&cands) {
            return Ok(Some(f));
        }
        Err((span, format!("cannot tell which overload of `{m}` this call runs")))
    }

    /// `key_at` for an analysis of code that may not be running (no guard): the declaration's
    /// key of a local the compiler resolves, else the name.
    fn vkey(&self, name: &str, span: Span) -> String {
        if self.bound.iter().any(|b| b == name) {
            return name.to_string();
        }
        self.prog
            .names
            .as_ref()
            .and_then(|n| self.resolve_at(n, name, span))
            .unwrap_or_else(|| name.to_string())
    }

    /// What `name` at `span` names (see `crate::hir::Names::resolve`), and in a function's
    /// spec, a name no parameter, return or state variable has: a local of the body's outermost
    /// block, which the postconditions read as the body left it.
    fn resolve_at(&self, names: &crate::hir::Names, name: &str, span: Span) -> Option<String> {
        if let Some(k) = self.shared_key(names, name, span) {
            return Some(k);
        }
        let k = names.resolve(name, span).or_else(|| {
            if self.is_state(name) {
                return None;
            }
            let d = names.exit_decl(span, name)?;
            Some(crate::hir::Names::key(name, d))
        });
        // a local that is another name for a memory reference is that reference
        k.map(|k| self.mem_rename.get(&k).cloned().unwrap_or(k))
    }

    /// For a name several state variables of the running contract share (`Contract::shared`),
    /// written at `span` where it names no local: the key of the one the compiler resolves. In
    /// code that is the declaration the identifier names; in a spec, what the name means where
    /// the spec is written (`Names::in_scope`), so a spec written in a base reads the base's
    /// variable and one written in the derived contract the derived contract's, whichever
    /// contract runs it. Where the compiler has no answer, which one it means would be a guess,
    /// and the function is refused (`unresolved`). None for every other name, for a local of
    /// the name, and for code the compiler resolves to no variable (a function, a builtin).
    fn shared_key(&self, names: &crate::hir::Names, name: &str, span: Span) -> Option<String> {
        if !self.c.shared.iter().any(|s| s == name) {
            return None;
        }
        let decl = match names.decl_of(span) {
            Some(d) => match names.var(d) {
                Some(v) if v.global => Some(d),
                _ => return None,
            },
            None if names.spec_decl(span, name).is_some() => return None,
            None if self.prog.spec_site(span) == span => return None,
            None => {
                let scope = self.prog.spec_scope(span);
                match names.in_scope(scope.as_deref(), self.prog.spec_site(span), name) {
                    Some(crate::hir::Meaning::Var(d)) => Some(*d),
                    Some(_) => return None,
                    None => None,
                }
            }
        };
        let sv = decl.and_then(|d| {
            self.c
                .state
                .iter()
                .find(|s| s.ghost_decl.is_none() && !s.span.is_dummy() && s.span.contains(d))
        });
        match sv {
            Some(sv) => Some(sv.name.clone()),
            None => {
                self.unresolved.borrow_mut().get_or_insert_with(|| {
                    (span, format!("cannot tell which state variable `{name}` names here"))
                });
                Some(name.to_string())
            }
        }
    }

    /// The name the running contract's state keys the variable `id` names by: for a name several
    /// of its state variables share, the key of the one the compiler resolves (`shared_key`),
    /// else the identifier's name, as every other state variable is keyed.
    fn sname(&self, id: &Ident) -> String {
        let n = id.as_str();
        match &self.prog.names {
            Some(names) if !self.bound.iter().any(|b| b == n) => {
                self.shared_key(names, n, id.span).unwrap_or_else(|| n.to_string())
            }
            _ => n.to_string(),
        }
    }

    /// Without the compiler's names, state is keyed by name: a contract several of whose state
    /// variables share a name (`Contract::shared`) cannot be modelled, and why.
    fn shared_by_name(&self, c: &Contract<'_>) -> Option<String> {
        if self.prog.names.is_some() {
            return None;
        }
        let n = c.shared.first()?;
        Some(format!(
            "several state variables of `{}` share the name `{n}`: state is keyed by name, and the compiler's names that tell them apart are unavailable",
            c.name
        ))
    }

    /// `vkey` of an identifier.
    fn vkey_id(&self, id: &Ident) -> String {
        self.vkey(id.as_str(), id.span)
    }

    /// The keys of the roots of lvalue `e` (see `walk::root`), for the syntactic analyses
    /// (`effects` and the rest): a local by its declaration's key, so that a local of a state
    /// variable's name is never taken for it, nor it for the local. In HIR mode a root the
    /// compiler resolves to no variable is `?name`: any variable of that name (see
    /// `any_named`), which over-approximates.
    fn roots(&self, e: &'a Expr<'a>) -> Vec<String> {
        walk::root_idents(e).iter().map(|i| self.akey(i)).collect()
    }

    /// The key of identifier `i` for the syntactic analyses (see `roots`).
    fn akey(&self, i: &Ident) -> String {
        let n = i.as_str();
        if self.bound.iter().any(|b| b == n) {
            return n.to_string();
        }
        match &self.prog.names {
            None => n.to_string(),
            Some(names) => self.resolve_at(names, n, i.span).unwrap_or_else(|| format!("?{n}")),
        }
    }

    /// A key of the analyses (see `roots`) without the `?` of a name the compiler did not
    /// resolve: the state variable of that name, if any.
    fn unq(k: &str) -> &str {
        k.strip_prefix('?').unwrap_or(k)
    }

    /// Whether analysis key `k` (see `roots`) may name the variable whose name or key is `n`.
    fn any_named(k: &str, n: &str) -> bool {
        k == n || k.strip_prefix('?').is_some_and(|m| m == crate::hir::Names::display(n))
    }

    /// Whether a variable of the name `id` spells is bound (in HIR mode, of any declaration):
    /// what a check that `id` is no contract, library or function name asks.
    fn bound_name(&self, id: &str) -> bool {
        self.env.contains_key(id)
            || (self.prog.names.is_some()
                && self.env.keys().any(|k| crate::hir::Names::display(k) == id))
    }

    /// The keys of a parameter list's variables (`decl_key`), an unnamed one keyed `""`.
    fn hdr_keys(&self, ps: &[ast::VariableDefinition<'_>]) -> Vec<String> {
        ps.iter()
            .map(|p| p.name.map(|n| self.decl_key(n.as_str(), n.span)).unwrap_or_default())
            .collect()
    }

    /// The keys of function `f`'s parameters, in order (an unnamed one is keyed by the name
    /// `Func::params` gives it).
    fn param_keys(&self, f: &Func<'a>) -> Vec<String> {
        f.item
            .header
            .parameters
            .iter()
            .zip(&f.params)
            .map(|(p, (n, _))| match p.name {
                Some(i) => self.decl_key(i.as_str(), i.span),
                None => n.clone(),
            })
            .collect()
    }

    /// `f`'s parameters by key, with their types.
    fn keyed_params(&self, f: &Func<'a>) -> Vec<(String, Ty)> {
        self.param_keys(f).into_iter().zip(f.params.iter().map(|(_, t)| t.clone())).collect()
    }

    /// `f`'s returns by key, with their types (what a `Frame` holds).
    fn keyed_rets(&self, f: &Func<'a>) -> Vec<(String, Ty)> {
        self.ret_keys(f).into_iter().zip(f.rets.iter().map(|(_, t)| t.clone())).collect()
    }

    /// The key of the local declared with name `name` at `decl` (its name's span).
    fn decl_key(&self, name: &str, decl: Span) -> String {
        match &self.prog.names {
            Some(_) if !decl.is_dummy() => crate::hir::Names::key(name, decl),
            _ => name.to_string(),
        }
    }

    /// The key of the local a declaration declares (`decl_key` of its name).
    fn var_key(&self, v: &ast::VariableDefinition<'_>) -> String {
        match v.name {
            Some(n) => self.decl_key(n.as_str(), n.span),
            None => String::new(),
        }
    }

    /// The keys of function `f`'s returns, in order (an unnamed one is keyed by the name
    /// `Func::rets` gives it).
    fn ret_keys(&self, f: &Func<'a>) -> Vec<String> {
        f.item
            .header
            .returns()
            .iter()
            .zip(&f.rets)
            .map(|(p, (n, _))| match p.name {
                Some(i) => self.decl_key(i.as_str(), i.span),
                None => n.clone(),
            })
            .collect()
    }

    /// Where a state variable `n` is held while a local of its name shadows it. Every other
    /// part of the verifier reads state by its bare name, which while a shadowing local is in
    /// scope names the local.
    fn st_key(n: &str) -> String {
        format!("@st.{n}")
    }

    /// Whether `n` names a variable of the running contract's storage.
    fn is_state(&self, n: &str) -> bool {
        self.c.state.iter().any(|s| s.name == n && !s.constant)
    }

    /// The key that holds state variable `n` now: its bare name, or `st_key` while shadowed.
    fn skey(&self, n: &str) -> String {
        let k = Self::st_key(n);
        if self.env.contains_key(&k) { k } else { n.to_string() }
    }

    /// Before a local, parameter or return variable `n` is bound: a state variable of that
    /// name, not already shadowed, moves to `st_key`, where the state's own readers and writers
    /// (calls, invariants, havoc) still find it. Whether this call moved it.
    fn shadow(&mut self, n: &str) -> bool {
        if !self.is_state(n) {
            return false;
        }
        let k = Self::st_key(n);
        if self.env.contains_key(&k) {
            return false;
        }
        match self.env.remove(n) {
            Some(v) => {
                self.env.insert(k, v);
                true
            }
            None => false,
        }
    }

    /// `env` with every shadowed state variable under its own name again, and the locals that
    /// shadowed them dropped: the state as code outside the running body sees it.
    fn storage_view(env: &Env) -> Env {
        let mut out = env.clone();
        for k in env.keys().filter(|k| k.starts_with("@st.")) {
            let v = out.remove(k).unwrap();
            out.insert(k[4..].to_string(), v);
        }
        out
    }

    /// Runs `f` with every shadowed state variable under its own name (see `storage_view`),
    /// then shadows them again, keeping what `f` wrote to them.
    fn with_storage<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let names: Vec<String> =
            self.env.keys().filter_map(|k| k.strip_prefix("@st.")).map(str::to_string).collect();
        if names.is_empty() {
            return f(self);
        }
        let mut locals = vec![];
        for n in &names {
            let l = self.env.remove(n);
            let v = self.env.remove(&Self::st_key(n)).unwrap();
            self.env.insert(n.clone(), v);
            locals.push(l);
        }
        let r = f(self);
        for (n, l) in names.into_iter().zip(locals) {
            if let Some(v) = self.env.remove(&n) {
                self.env.insert(Self::st_key(&n), v);
            }
            if let Some(l) = l {
                self.env.insert(n, l);
            }
        }
        r
    }

    /// A contract invariant (or other spec over the state alone) in the current state.
    fn eval_state_spec(&mut self, e: &'a Expr<'a>) -> R<Val> {
        self.with_storage(|s| s.eval_spec(e))
    }

    /// Binds the locals `split_locals` took out again, each shadowing the state variable of
    /// its name.
    fn restore_locals(&mut self, locals: Env) {
        for (k, v) in locals {
            self.shadow(&k);
            self.env.insert(k, v);
        }
    }

    /// Where every storage pointer points now.
    fn ptr_state(&self) -> PtrState<'a> {
        (self.aliases.clone(), self.alias_env.clone(), self.slocals.clone())
    }

    fn set_ptr_state(&mut self, p: PtrState<'a>) {
        (self.aliases, self.alias_env, self.slocals) = p;
    }

    /// Whether two pointer states point every storage pointer at the same location.
    fn same_ptrs(a: &PtrState<'a>, b: &PtrState<'a>) -> bool {
        let same_env = |x: &Env, y: &Env| {
            x.len() == y.len()
                && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| w.t == v.t && w.len == v.len))
        };
        a.2 == b.2
            && a.0.len() == b.0.len()
            && a.0.iter().all(|(k, t)| b.0.get(k).is_some_and(|u| std::ptr::eq(*t, *u)))
            && a.1.len() == b.1.len()
            && a.1.iter().all(|(k, e)| b.1.get(k).is_some_and(|f| same_env(e, f)))
    }

    /// A local of `name` names calldata while it is in scope exactly when it is declared so.
    fn note_calldata(&mut self, name: &str, loc: Option<ast::DataLocation>) {
        if loc == Some(ast::DataLocation::Calldata) {
            self.cd_params.insert(name.to_string());
        } else {
            self.cd_params.remove(name);
        }
    }

    /// A memory or value local of key `k` (see `key`) names no storage pointer while it is
    /// in scope.
    fn unalias(&mut self, k: &str) {
        self.slocals.remove(k);
        self.aliases.remove(k);
        self.alias_env.remove(k);
    }

    /// A block's statements without a scope of their own: a function, modifier or constructor
    /// body, whose names its specs still read when it returns.
    fn exec_block_stmts(&mut self, b: &'a ast::Block<'a>) -> R<()> {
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
                let v = self.eval_spec(sp.expr)?;
                if tag == "assert" {
                    self.prove(&v.t, "assertion failed", sp.span, Some(sp));
                } else {
                    self.assume(&v.t);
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
        // The verified function's own `@custom:succeeds-to-here` statement, not a nested run of
        // its body (through `this`).
        if self.depth == 0 && self.live_marks.contains(&s.span) {
            self.env.insert(REACHED.into(), Self::val(Ty::Bool, "true"));
        }
        if let Some(specs) = prog.stmt_specs.get(&s.span) {
            for (tag, sp) in specs {
                match tag.as_str() {
                    "assert" => {
                        let v = self.eval_spec(sp.expr)?;
                        self.prove(&v.t, "assertion failed", sp.span, Some(sp));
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
            // another name for a memory reference (see `memalias::must_alias`): binds nothing,
            // its identifiers resolve to that reference
            StmtKind::DeclSingle(v) if self.mem_rename.contains_key(&self.var_key(v)) => {}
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
                let key = self.var_key(v);
                let init: &'a Expr<'a> = v.initializer.as_deref().unwrap();
                // A storage pointer: reads and writes go to the aliased location, whose index
                // values are fixed where the pointer is bound.
                let cap;
                let init = match &init.peel_parens().kind {
                    ExprKind::Ident(i) => {
                        let ik = self.key(i);
                        cap = self.alias_env.get(&ik).cloned();
                        self.aliases.get(&ik).copied().unwrap_or(init)
                    }
                    _ => {
                        cap = self.index_capture(init)?;
                        init
                    }
                };
                self.note_decl(&name, &key);
                self.env.remove(&key);
                self.slocals.insert(key.clone());
                match cap {
                    Some(c) => self.alias_env.insert(key.clone(), c),
                    None => self.alias_env.remove(&key),
                };
                self.aliases.insert(key, init);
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
                let Some((t, env)) = self.ret_alias.take() else {
                    return Err((
                        s.span,
                        format!(
                            "storage pointer `{name}` from a call whose result we cannot follow"
                        ),
                    ));
                };
                let key = self.var_key(v);
                self.note_decl(&name, &key);
                self.env.remove(&key);
                self.slocals.insert(key.clone());
                self.alias_env.insert(key.clone(), env);
                self.aliases.insert(key, t);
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
                let key = self.var_key(v);
                self.note_decl(&name, &key);
                self.env.remove(&key);
                self.slocals.insert(key);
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
                let key = self.var_key(v);
                self.note_decl(&name, &key);
                self.unalias(&key);
                self.note_calldata(&key, v.data_location);
                self.bind(&key, ty, val);
            }
            StmtKind::DeclMulti(vars, e) => {
                let vals = self.eval_multi(e)?;
                for (v, val) in vars.iter().zip(vals) {
                    if let Some(v) = v.as_ref().unspan() {
                        let ty = self.ty_of_decl(&v.ty);
                        let name = v.name.map(|n| n.as_str().to_string()).unwrap_or_default();
                        let key = self.var_key(v);
                        self.note_decl(&name, &key);
                        self.unalias(&key);
                        self.note_calldata(&key, v.data_location);
                        self.bind(&key, ty, val);
                    }
                }
            }
            StmtKind::Expr(e) => {
                self.eval_multi(e)?;
            }
            StmtKind::Block(b) => self.exec_block(b)?,
            StmtKind::UncheckedBlock(b) => {
                let u = self.unchecked;
                self.unchecked = true;
                self.exec_block(b)?;
                self.unchecked = u;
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
                let p0 = self.ptr_state();
                self.assume(&cv.t);
                self.exec_stmt(a)?;
                let s1 = (
                    std::mem::replace(&mut self.guard, g0),
                    std::mem::replace(&mut self.env, env0),
                );
                let p1 = self.ptr_state();
                self.set_ptr_state(p0);
                self.assume(&format!("(not {})", cv.t));
                if let Some(b) = b {
                    self.exec_stmt(b)?;
                }
                let s2 = (self.guard.clone(), self.env.clone());
                // Storage pointers are not merged: branches that both go on must leave each
                // pointing where the other does.
                if s2.0 == "false" {
                    self.set_ptr_state(p1);
                } else if s1.0 != "false" && !Self::same_ptrs(&p1, &self.ptr_state()) {
                    return Err((
                        s.span,
                        "storage pointer pointed at different locations on the branches of an `if` is not supported".into(),
                    ));
                }
                let (g, e) = self.merge(vec![s1, s2]);
                self.guard = g;
                self.env = e;
            }
            StmtKind::While(c, body) => self.exec_loop(s, Some(c), None, body)?,
            StmtKind::For { init, cond, next, body } => {
                // The init declaration is in scope for the loop only.
                self.decl_scopes.push(vec![]);
                let r = match init {
                    Some(i) => self.exec_stmt(i),
                    None => Ok(()),
                }
                .and_then(|()| self.exec_loop(s, cond.as_deref(), next.as_deref(), body));
                self.end_scope();
                r?;
            }
            StmtKind::Return(e) => {
                let rets = self.frames.last().map(|f| f.rets.clone()).unwrap_or_default();
                let vals = match e {
                    Some(e) => self.eval_multi(e)?,
                    None => vec![],
                };
                // The blocks the return leaves end: their names stand for what they did before,
                // and then the return variables take the values returned.
                let mut env = self.unwound(0);
                // In a modifier's own body (never under its `_`): the call returns what the last
                // `_` returned, so the function's locals come back in place of the modifier's,
                // as at the modifier's end (`exec_fn_body_inner`).
                if self.cur.last().is_some_and(String::is_empty)
                    && let Some(ph) = self.ph.last()
                {
                    let fn_locals = ph.cur.clone();
                    let saved = std::mem::replace(&mut self.env, env);
                    self.split_locals();
                    self.restore_locals(fn_locals);
                    env = std::mem::replace(&mut self.env, saved);
                }
                for ((n, ty), v) in rets.iter().zip(vals) {
                    let v = Self::coerce(ty, v);
                    env.insert(n.clone(), Var { ty: ty.clone(), t: v.t, len: v.len });
                }
                let st = (self.guard.clone(), env);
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
                let depth = self.loops.last().map_or(0, |l| l.depth);
                let st = (self.guard.clone(), self.unwound(depth));
                self.loops
                    .last_mut()
                    .ok_or((s.span, "break outside loop".to_string()))?
                    .breaks
                    .push(st);
                self.guard = "false".into();
            }
            StmtKind::Continue => {
                let depth = self.loops.last().map_or(0, |l| l.depth);
                let st = (self.guard.clone(), self.unwound(depth));
                self.loops
                    .last_mut()
                    .ok_or((s.span, "continue outside loop".to_string()))?
                    .conts
                    .push(st);
                self.guard = "false".into();
            }
            StmtKind::Placeholder => {
                let Ph { f, next: i, entry, runs, .. } =
                    self.ph.pop().ok_or((s.span, "placeholder outside modifier".to_string()))?;
                // Each `_` runs the body as a call of its own, as the compiler (and solc's
                // via-IR) lowers it: the parameters as the modifier received them and the
                // returns at their values on entry, never what an earlier `_` left in them.
                // A memory parameter is a reference, though: what an earlier run wrote through
                // it stays, and a body that may write one is refused when it runs again.
                let written = |(p, (n, ty)): &(&ast::VariableDefinition<'_>, &(String, Ty))| {
                    Self::mem_ref_param(p, ty)
                        && f.item
                            .body
                            .as_ref()
                            .is_some_and(|b| self.name_written(b, n, Span::DUMMY))
                };
                if runs > 0
                    && let Some((_, (n, _))) =
                        f.item.header.parameters.iter().zip(&f.params).find(written)
                {
                    return Err((
                        s.span,
                        format!(
                            "`_` runs the function body again, and the body may write its memory parameter `{n}`: not supported"
                        ),
                    ));
                }
                let mod_locals = self.split_locals();
                self.restore_locals(entry.clone());
                self.frames.push(Frame { rets: self.keyed_rets(f), exits: vec![] });
                // The function's body runs with its own calldata parameters.
                let cd = self.frame_of(f.item).0;
                let saved_cd = std::mem::replace(&mut self.cd_params, cd);
                // The modifier's storage pointers stay bound across `_`: what the function body
                // declares of their names is its own.
                let ptrs = (self.slocals.clone(), self.aliases.clone(), self.alias_env.clone());
                self.mem_under_ph += 1;
                let r = self.exec_fn_body(f, i);
                self.mem_under_ph -= 1;
                self.cd_params = saved_cd;
                // The function's own storage returns keep what its body bound them to: the call
                // returns them once the modifier ends.
                let rets: Vec<_> = self
                    .ret_keys(f)
                    .into_iter()
                    .map(|k| {
                        let sl = self.slocals.contains(&k);
                        let al = self.aliases.get(&k).copied();
                        let ae = self.alias_env.get(&k).cloned();
                        (k, sl, al, ae)
                    })
                    .collect();
                (self.slocals, self.aliases, self.alias_env) = ptrs;
                // Held apart until the whole call returns: the modifier's own names after `_`
                // never see them (see `exec_fn_body`).
                // An inner modifier's `_` (the same call's) already held what the body bound; an
                // outer one sees only its restored names, so it adds or replaces bound entries
                // only.
                if let Some(top) = self.ret_ptr_stash.last_mut() {
                    let held = top.get_or_insert_with(Vec::new);
                    for e in rets {
                        if e.2.is_none() {
                            continue;
                        }
                        match held.iter_mut().find(|h| h.0 == e.0) {
                            Some(h) => *h = e,
                            None => held.push(e),
                        }
                    }
                }
                r?;
                let fr = self.frames.pop().unwrap();
                let mut st = fr.exits;
                st.push((self.guard.clone(), self.env.clone()));
                let (g, e) = self.merge(st);
                self.guard = g;
                self.env = e;
                // What the run gives back is what it returned: the parameters stay as the
                // modifier received them.
                let after = self.split_locals();
                let mut cur = entry.clone();
                for n in self.ret_keys(f) {
                    if let Some(v) = after.get(&n) {
                        cur.insert(n, v.clone());
                    }
                }
                self.restore_locals(mod_locals);
                self.ph.push(Ph { f, next: i, entry, cur, runs: runs + 1 });
            }
            StmtKind::Assembly(a) => self.exec_asm(a, s.span)?,
            StmtKind::Try(t) => {
                // The callee either returns (the first clause runs with its results) or reverts,
                // undoing everything it did, and one of the catch clauses runs. Which one is
                // chosen nondeterministically; a failure no clause catches reverts us too.
                // Evaluating the call's receiver, options and arguments is the caller's work: its
                // writes and assumptions stay on both the success and the catch paths.
                let sel = self.decl("try_path", &Ty::Uint(8));
                let mut states = vec![];
                self.try_checkpoint = None;
                let saved_try = self.try_call.replace(t.expr.span);
                let vals = self.eval_multi(t.expr);
                self.try_call = saved_try;
                let vals = vals?;
                let cp = self.try_checkpoint.take().ok_or((
                    s.span,
                    "try on a call that is not modelled as an external call".to_string(),
                ))?;
                self.assume(&format!("(= {sel} 0)"));
                if let Some(c) = t.clauses.first() {
                    // A clause's parameters are in scope in its block only.
                    self.decl_scopes.push(vec![]);
                    for (p, val) in c.args.iter().zip(vals) {
                        if let Some(n) = p.name {
                            let ty = self.ty_of_decl(&p.ty);
                            let key = self.decl_key(n.as_str(), n.span);
                            self.note_decl(n.as_str(), &key);
                            self.unalias(&key);
                            self.cd_params.remove(&key);
                            self.bind(&key, ty, val);
                        }
                    }
                    let r = self.exec_block(&c.block);
                    self.end_scope();
                    r?;
                }
                let mut joined_ptrs: Option<PtrState<'a>> = None;
                let success_guard = self.guard.clone();
                let success_ptrs = self.ptr_state();
                states.push((
                    std::mem::replace(&mut self.guard, cp.guard.clone()),
                    std::mem::replace(&mut self.env, cp.env.clone()),
                ));
                self.set_ptr_state(clone_ptr_state(&cp.ptrs));
                if !join_ptr_state(&mut joined_ptrs, &success_guard, success_ptrs) {
                    return Err((
                        s.span,
                        "storage pointer pointed at different locations on the branches of a `try` is not supported"
                            .into(),
                    ));
                }
                for (i, c) in t.clauses.iter().enumerate().skip(1) {
                    self.set_ptr_state(clone_ptr_state(&cp.ptrs));
                    self.assume(&format!("(= {sel} {i})"));
                    self.decl_scopes.push(vec![]);
                    for p in c.args.iter() {
                        if let Some(n) = p.name {
                            let ty = self.ty_of_decl(&p.ty);
                            let v = self.fresh_var(n.as_str(), &ty);
                            let key = self.decl_key(n.as_str(), n.span);
                            self.note_decl(n.as_str(), &key);
                            self.unalias(&key);
                            self.cd_params.remove(&key);
                            self.bind(&key, ty, v);
                        }
                    }
                    let r = self.exec_block(&c.block);
                    self.end_scope();
                    r?;
                    let branch_guard = self.guard.clone();
                    let branch_ptrs = self.ptr_state();
                    states.push((
                        std::mem::replace(&mut self.guard, cp.guard.clone()),
                        std::mem::replace(&mut self.env, cp.env.clone()),
                    ));
                    self.set_ptr_state(clone_ptr_state(&cp.ptrs));
                    if !join_ptr_state(&mut joined_ptrs, &branch_guard, branch_ptrs) {
                        return Err((
                            s.span,
                            "storage pointer pointed at different locations on the branches of a `try` is not supported"
                                .into(),
                        ));
                    }
                }
                if let Some(ptrs) = joined_ptrs {
                    self.set_ptr_state(ptrs);
                } else {
                    self.set_ptr_state(clone_ptr_state(&cp.ptrs));
                }
                let (g, e) = self.merge(states);
                self.guard = g;
                self.env = e;
            }
            StmtKind::DoWhile(body, cond) => self.exec_do_while(s, body, cond)?,
        }
        Ok(())
    }

    /// Remove and return the local (non-state, non-environment) bindings of `env`: a state
    /// variable a local shadowed is under its own name again.
    fn split_locals(&mut self) -> Env {
        let keys: Vec<String> = self
            .env
            .keys()
            .filter(|k| {
                !(k.contains('.')
                    || *k == "this"
                    || self.is_state(k) && !self.env.contains_key(&Self::st_key(k)))
            })
            .cloned()
            .collect();
        let out: Env = keys
            .into_iter()
            .map(|k| {
                let v = self.env.remove(&k).unwrap();
                (k, v)
            })
            .collect();
        let held: Vec<String> =
            self.env.keys().filter(|k| k.starts_with("@st.")).cloned().collect();
        for k in held {
            let v = self.env.remove(&k).unwrap();
            self.env.insert(k[4..].to_string(), v);
        }
        out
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
        ty_of(self.prog, &self.c.lin, t)
    }

    fn loop_targets(
        &self,
        cond: Option<&'a Expr<'a>>,
        body: &'a Stmt<'a>,
        next: Option<&'a Expr<'a>>,
    ) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut all_state = false;
        let visit = |e: &'a Expr<'a>, out: &mut BTreeSet<String>, all: &mut bool| {
            walk::sub_exprs(e, &mut |x| self.effects(x, out, all, &mut FxHashSet::default()));
        };
        // The guard runs at every head too: what it writes changes between iterations.
        for e in cond.into_iter().chain(next) {
            visit(e, &mut out, &mut all_state);
        }
        walk::all_stmts(body, &mut |s| {
            walk::stmt_exprs(s, &mut |e| visit(e, &mut out, &mut all_state));
            if let StmtKind::Assembly(a) = &s.kind {
                yul::asm_effects(
                    &a.block,
                    &mut out,
                    &mut all_state,
                    self.lock_modset.get(),
                    &|i| self.akey(i),
                    &FxHashSet::default(),
                );
                if out.contains("__raw") {
                    out.extend(self.slot_taken.iter().cloned());
                }
            }
            if let Some(specs) = self.prog.stmt_specs.get(&s.span) {
                for (tag, sp) in specs {
                    if tag == "ghost" {
                        visit(sp.expr, &mut out, &mut all_state);
                    }
                }
            }
        });
        let mut al = self.alias_roots(&[body], &[]);
        // The effects above are by key: a bound pointer stands for what it points at.
        let mut bound: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for (k, v) in &self.aliases {
            bound.entry(k.clone()).or_default().extend(self.roots(v));
        }
        for (n, roots) in bound {
            al.entry(n).or_insert(roots);
        }
        let mut out = Self::expand(out, &al);
        if out.remove("*") {
            all_state = true;
        }
        if all_state {
            for sv in self.c.state.iter().filter(|s| !s.constant && !s.immutable) {
                out.insert(sv.name.clone());
            }
        }
        // A name the compiler did not resolve: every variable of that name.
        let unresolved: Vec<String> = out.iter().filter(|k| k.starts_with('?')).cloned().collect();
        for u in unresolved {
            out.remove(&u);
            for k in self.env.keys() {
                if Self::any_named(&u, k) {
                    out.insert(k.clone());
                }
            }
            out.insert(Self::unq(&u).to_string());
        }
        out.into_iter()
            .filter(|n| self.env.contains_key(n) || self.env.contains_key(&Self::st_key(n)))
            .collect()
    }

    /// Syntactic write effects of one expression node (names may be locals, params or storage
    /// aliases; callers expand aliases and filter to state).
    fn effects(
        &self,
        e: &'a Expr<'a>,
        out: &mut BTreeSet<String>,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        match &e.kind {
            ExprKind::Assign(l, ..) => out.extend(self.roots(l)),
            ExprKind::Unary(op, x) if op.kind.has_side_effects() => out.extend(self.roots(x)),
            ExprKind::Delete(x) => out.extend(self.roots(x)),
            ExprKind::Call(callee, args) => {
                let callee = match &callee.kind {
                    ExprKind::CallOptions(c, opts) => {
                        if opts.iter().any(|o| o.name.name == sym::value) {
                            out.insert("__balance".into());
                        }
                        c
                    }
                    _ => callee,
                };
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                match &callee.kind {
                    ExprKind::New(t) => {
                        out.insert("__created".into());
                        // contract creation runs outside code
                        if matches!(t.kind, ast::TypeKind::Custom(_)) && !self.lock_modset.get() {
                            *all = true;
                        }
                    }
                    ExprKind::Ident(id) => {
                        let n = id.as_str();
                        let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
                        let scope = self.walk_scope.borrow().last().copied().unwrap_or(self.c);
                        let named: Vec<&'p Func<'a>> = scope
                            .funcs
                            .iter()
                            .chain(free)
                            .filter(|f| f.name == n && f.params.len() == argv.len())
                            .collect();
                        // a function pointer, or a variable of the body this call is in that
                        // shadows the functions of that name: any function it may hold
                        if (named.is_empty() && !self.names_no_pointer(n)) || self.var_named(n) {
                            self.ptr_call_effects(args, &argv, out, all, seen);
                        }
                        for f in named {
                            self.call_effects_named(callee.span, f, args, 0, &argv, out, all, seen);
                        }
                    }
                    ExprKind::Member(base, m) => {
                        let m = m.as_str();
                        // An address's call, delegatecall or callcode runs outside code, and a
                        // delegatecall or callcode runs it on this contract's own storage: it may
                        // write anything, before anything resolves the call (a variable
                        // may be named like a library, and a library may declare functions of
                        // those names, which then only add their own effects).
                        if matches!(m, "delegatecall" | "callcode")
                            || (m == "call" && !self.lock_modset.get())
                        {
                            *all = true;
                        }
                        // A call the type checker resolves to a function `using for` attaches
                        // runs that function alone, with the receiver as its first argument.
                        if let Some((_, f)) = self.resolved_lib_fn(callee.span, true) {
                            let mut a2: Vec<&'a Expr<'a>> = vec![&**base];
                            a2.extend(argv.iter().copied());
                            self.call_effects_named(callee.span, f, args, 1, &a2, out, all, seen);
                            return;
                        }
                        if m == "push" || m == "pop" {
                            out.extend(self.roots(base));
                            // A bound library method of that name may be what runs instead.
                            let cands = self.prog.using_fns(m, argv.len());
                            let mut a2: Vec<&'a Expr<'a>> = vec![&**base];
                            a2.extend(argv.iter().copied());
                            for (_, f) in cands {
                                self.call_effects_named(
                                    callee.span,
                                    f,
                                    args,
                                    1,
                                    &a2,
                                    out,
                                    all,
                                    seen,
                                );
                            }
                            return;
                        }
                        if (m == "transfer" || m == "send") && argv.len() == 1 {
                            out.insert("__balance".into());
                            // The recipient's code runs with the stipend, which can still write
                            // transient storage (see `transfer_send`).
                            for sv in self.c.state.iter().filter(|s| s.transient) {
                                out.insert(sv.name.clone());
                            }
                        }
                        if let ExprKind::Ident(b) = &base.kind {
                            let b = b.as_str();
                            if (b == "abi" && self.prog.global(b))
                                || self.prog.udvt_named(base).is_some()
                            {
                                return;
                            }
                            if b == "super" {
                                // any definition super may reach (over-approximation), of the
                                // overload the type checker resolves when it has
                                let fs: Vec<&'p Func<'a>> = self
                                    .c
                                    .funcs
                                    .iter()
                                    .chain(self.c.overridden.iter())
                                    .filter(|f| f.name == m && f.params.len() == argv.len())
                                    .collect();
                                for f in self.may_be_overload(fs, callee.span) {
                                    self.call_effects_named(
                                        callee.span,
                                        f,
                                        args,
                                        0,
                                        &argv,
                                        out,
                                        all,
                                        seen,
                                    );
                                }
                                return;
                            }
                            // `B.f(..)` that the compiler resolves to a base's function: that
                            // function's effects
                            if let Some(f) = self.base_call_target(callee.span, b) {
                                self.call_effects_named(
                                    callee.span,
                                    f,
                                    args,
                                    0,
                                    &argv,
                                    out,
                                    all,
                                    seen,
                                );
                                return;
                            }
                            // Otherwise (no HIR, or the compiler resolved no base function),
                            // `A.f(..)` for a contract `A` of the hierarchy: any definition of that
                            // name it may run (over-approximation), as for `super`
                            if !self.bound_name(b) && self.c.lin.iter().any(|x| x == b) {
                                let fs: Vec<&'p Func<'a>> = self
                                    .c
                                    .funcs
                                    .iter()
                                    .chain(self.c.overridden.iter())
                                    .filter(|f| f.name == m && f.params.len() == argv.len())
                                    .collect();
                                if !fs.is_empty() {
                                    for f in self.may_be_overload(fs, callee.span) {
                                        self.call_effects_named(
                                            callee.span,
                                            f,
                                            args,
                                            0,
                                            &argv,
                                            out,
                                            all,
                                            seen,
                                        );
                                    }
                                    return;
                                }
                            }
                            if let Some(lib) = self
                                .prog
                                .contract(b)
                                .filter(|c| c.kind == ast::ContractKind::Library)
                            {
                                // the function the type checker resolves `L.f` to, else any
                                // of the name and arity
                                let resolved = self
                                    .resolved_lib_fn(callee.span, false)
                                    .filter(|(l, _)| std::ptr::eq(*l, lib));
                                if let Some((_, f)) = resolved {
                                    self.call_effects_named(
                                        callee.span,
                                        f,
                                        args,
                                        0,
                                        &argv,
                                        out,
                                        all,
                                        seen,
                                    );
                                    return;
                                }
                                for f in lib
                                    .funcs
                                    .iter()
                                    .filter(|f| f.name == m && f.params.len() == argv.len())
                                {
                                    self.call_effects_named(
                                        callee.span,
                                        f,
                                        args,
                                        0,
                                        &argv,
                                        out,
                                        all,
                                        seen,
                                    );
                                }
                                return;
                            }
                        }
                        // Execution picks the overload by the receiver's type, so each
                        // candidate's effects count.
                        let cands = self.prog.using_fns(m, argv.len());
                        if !cands.is_empty() {
                            let mut a2: Vec<&'a Expr<'a>> = vec![&**base];
                            a2.extend(argv.iter().copied());
                            for (_, f) in cands {
                                self.call_effects_named(
                                    callee.span,
                                    f,
                                    args,
                                    1,
                                    &a2,
                                    out,
                                    all,
                                    seen,
                                );
                            }
                            return;
                        }
                        // a delegatecall or callcode runs outside code on this contract's own
                        // storage: it may write anything, under a held lock and in a library
                        // summary's own writes too
                        if !self.static_member(m, argv.len())
                            && (!self.lock_modset.get() || matches!(m, "delegatecall" | "callcode"))
                        {
                            *all = true;
                        }
                    }
                    // a call through a pointer some expression computes
                    ExprKind::Call(..)
                    | ExprKind::Index(..)
                    | ExprKind::Ternary(..)
                    | ExprKind::Tuple(..) => self.ptr_call_effects(args, &argv, out, all, seen),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Whether `n` may name a function pointer where the call `effects` meets runs: a
    /// function-typed variable the body being walked declares (see `fn_ptr_names`), or, in the
    /// running body, one execution has bound (the bindings it calls through, which follow base
    /// initializers and inlined bodies), or a function-typed state variable, which may shadow a
    /// free function.
    fn var_named(&self, n: &str) -> bool {
        let declared = match self.effect_frames.borrow().last() {
            Some(names) => names.contains(n),
            // a local of that name, of any declaration (its key has the name)
            None => self.env.iter().any(|(k, v)| {
                (k == n || crate::hir::Names::display(k) == n)
                    && matches!(v.ty, Ty::Fn(_) | Ty::Opaque)
            }),
        };
        declared
            || self
                .c
                .state
                .iter()
                .any(|v| crate::hir::Names::display(&v.name) == n && matches!(v.ty, Ty::Fn(_)))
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
        (BUILTINS.contains(&n) && self.prog.global(n))
            || (n == "real" && !self.prog.declares("real"))
            || n.starts_with("__q")
            || self.prog.is_type_name(n)
            // An error's or event's constructor, only where no function or variable (state,
            // local or parameter) anywhere takes the name: a call of such a name may run that
            // function, or one a variable of that name holds.
            || (self.prog.error_names.contains(n)
                && !self.prog.variables.contains(n)
                && !self.prog.contracts.iter().any(|c| {
                    c.funcs.iter().any(|f| f.name == n)
                        || c.state.iter().any(|s| crate::hir::Names::display(&s.name) == n)
                }))
    }

    /// What a call through a function pointer may write: what any internal function of its
    /// arity may (a pointer holds only functions of the program, else the call fails).
    fn ptr_call_effects(
        &self,
        call_args: &'a ast::CallArgs<'a>,
        argv: &[&'a Expr<'a>],
        out: &mut BTreeSet<String>,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        if matches!(call_args.kind, ast::CallArgsKind::Named(_)) {
            *all = true;
            return;
        }
        let libs = self.prog.contracts.iter().filter(|c| c.kind == ast::ContractKind::Library);
        let fs: Vec<&'p Func<'a>> = self
            .c
            .funcs
            .iter()
            .chain(libs.flat_map(|c| c.funcs.iter()))
            .filter(|f| f.params.len() == argv.len() && !f.item.kind.is_modifier())
            .collect();
        for f in fs {
            self.call_effects(f, argv, out, all, seen);
        }
    }

    /// The effects of calling `f` with a call's arguments, named ones placed in parameter order.
    /// A named call whose arguments do not bind is an unknown write set, not a guess.
    #[allow(clippy::too_many_arguments)]
    fn call_effects_named(
        &self,
        callee: Span,
        f: &'p Func<'a>,
        call_args: &'a ast::CallArgs<'a>,
        skip: usize,
        args: &[&'a Expr<'a>],
        out: &mut BTreeSet<String>,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        match self.order_call_args(callee, f, call_args, skip, args.to_vec(), Span::DUMMY) {
            Ok(args) => self.call_effects(f, &args, out, all, seen),
            Err(_) => *all = true,
        }
    }

    fn call_effects(
        &self,
        f: &'p Func<'a>,
        args: &[&'a Expr<'a>],
        out: &mut BTreeSet<String>,
        all: &mut bool,
        seen: &mut FxHashSet<String>,
    ) {
        // A memory object passed by reference: what the callee writes through its parameter the
        // caller sees through its own name, so a loop that makes the call changes that name.
        if let Some(calls) = self.mem_walk.borrow_mut().as_mut() {
            for (i, p) in f.item.header.parameters.iter().enumerate() {
                if Self::mem_ref_param(p, &f.params[i].1)
                    && let Some(a) = args.get(i)
                {
                    calls.push((f, f.params[i].0.clone(), self.roots(a)));
                }
            }
            return;
        }
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if Self::mem_ref_param(p, &f.params[i].1)
                && self.mem_param_written(f, &f.params[i].0)
                && let Some(a) = args.get(i)
            {
                let roots = self.roots(a);
                let mut w = self.mem_call_writes.borrow_mut();
                for r in &roots {
                    w.push((f.name.clone(), r.clone()));
                }
                out.extend(roots);
            }
        }
        match self.modset_raw(f, seen) {
            None => *all = true,
            Some(raw) => {
                let pkeys = self.param_keys(f);
                for (i, p) in f.item.header.parameters.iter().enumerate() {
                    if p.data_location == Some(ast::DataLocation::Storage)
                        && raw.iter().any(|r| Self::any_named(r, &pkeys[i]))
                        && let Some(a) = args.get(i)
                    {
                        out.extend(self.roots(a));
                    }
                }
                let state: FxHashSet<&str> = self.c.state.iter().map(|s| s.name.as_str()).collect();
                out.extend(
                    raw.iter()
                        .map(|n| Self::unq(n))
                        .filter(|n| state.contains(n))
                        .map(str::to_string),
                );
            }
        }
    }

    /// Storage-pointer locals declared in these statements: name -> roots it points into.
    /// `extra`: storage-located return variables. A pointer from something we cannot trace (a
    /// call's result) points at "*": anything.
    fn alias_roots(
        &self,
        stmts: &[&'a Stmt<'a>],
        extra: &[String],
    ) -> FxHashMap<String, Vec<String>> {
        fn roots<'p, 'a>(vc: &Vc<'p, 'a>, e: &'a Expr<'a>) -> Vec<String> {
            match &e.peel_parens().kind {
                ExprKind::Ternary(_, a, b) => {
                    let mut v = roots(vc, a);
                    v.extend(roots(vc, b));
                    v
                }
                _ => {
                    let r = vc.roots(e);
                    if r.is_empty() { vec!["*".to_string()] } else { r }
                }
            }
        }
        let mut m: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut names: FxHashSet<String> = extra.iter().cloned().collect();
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && v.data_location == Some(ast::DataLocation::Storage)
                    && v.name.is_some()
                {
                    let k = self.var_key(v);
                    names.insert(k.clone());
                    let r = v.initializer.as_ref().map(|i| roots(self, i)).unwrap_or_default();
                    m.entry(k).or_default().extend(r);
                }
            });
        }
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        if let ExprKind::Assign(l, None, r) = &x.kind
                            && let ExprKind::Ident(i) = &l.peel_parens().kind
                        {
                            // a name the compiler did not resolve: any pointer of that name
                            let k = self.akey(i);
                            let hit: Vec<String> =
                                names.iter().filter(|n| Self::any_named(&k, n)).cloned().collect();
                            for n in hit {
                                m.entry(n).or_default().extend(roots(self, r));
                            }
                        }
                    })
                });
            });
        }
        m
    }

    fn expand(names: BTreeSet<String>, al: &FxHashMap<String, Vec<String>>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut work: Vec<String> = names.into_iter().collect();
        let mut seen = FxHashSet::default();
        while let Some(n) = work.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            match al.get(&n) {
                Some(rs) => work.extend(rs.iter().cloned()),
                None => {
                    out.insert(n);
                }
            }
        }
        out
    }

    fn static_member(&self, m: &str, nargs: usize) -> bool {
        // The address members, which take one argument; a contract's function of the same
        // name (a token's `transfer(to, amount)`) may run any code. `abi.*` never reaches here.
        if nargs == 1 && ["transfer", "send", "staticcall"].contains(&m) {
            return true;
        }
        // The address members that run other code, on this contract's storage too: never static,
        // whatever functions of their names the program declares.
        if matches!(m, "call" | "delegatecall" | "callcode") {
            return false;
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
    ) -> Option<(BTreeSet<String>, Option<BTreeSet<String>>)> {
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
        let own = self.modset(f, &mut FxHashSet::default());
        let mut out = own.clone();
        if calls_out && out.is_some() {
            let open: Vec<&'p Func<'a>> =
                self.c.funcs.iter().filter(|g| self.lock_open(g)).collect();
            let mut seen = FxHashSet::default();
            for g in open {
                match (self.modset(g, &mut seen), out.as_mut()) {
                    (Some(m), Some(o)) => o.extend(m),
                    _ => out = None,
                }
            }
        }
        self.lock_modset.set(false);
        let (own, out) = (own?, out?);
        // the lock's own state is never written under it: f doesn't reach it, and the open entry
        // points don't either
        let mut out: BTreeSet<String> = out.into_iter().filter(|n| !names.contains(n)).collect();
        // outside code changes these whether or not the lock is held: it can force ETH on us
        // (selfdestruct), and deploy or destroy code anywhere
        if calls_out {
            out.extend(["__balance".to_string(), "__code_epoch".to_string()]);
        }
        // invariants f's own writes can't touch hold afterwards when f calls out: f's proof
        // checks them before each of its calls, the open entry points keep them, and nothing after
        // the last call writes what they read
        // without a call out, the open entry points never run, so nothing new holds afterwards
        let keep = if calls_out { Some(own) } else { None };
        Some((out, keep))
    }

    /// The state variables a spec expression reads.
    fn spec_state_names(&self, e: &'a Expr<'a>) -> FxHashSet<String> {
        let mut out = FxHashSet::default();
        walk::sub_exprs(e, &mut |x| {
            if let ExprKind::Ident(i) = &x.kind
                && let n = self.sname(i)
                && self.c.state.iter().any(|s| s.name == n)
            {
                out.insert(n);
            }
        });
        out
    }

    /// State variables a function may write; None = anything (external calls).
    fn modset(&self, f: &'p Func<'a>, seen: &mut FxHashSet<String>) -> Option<BTreeSet<String>> {
        let raw = self.modset_raw(f, seen)?;
        let state: FxHashSet<&str> = self.c.state.iter().map(|s| s.name.as_str()).collect();
        Some(
            raw.iter()
                .map(|n| Self::unq(n))
                .filter(|n| state.contains(n))
                .map(str::to_string)
                .collect(),
        )
    }

    /// Names a function may write (state variables and its own storage parameters), with storage
    /// pointers resolved; None = anything.
    fn modset_raw(
        &self,
        f: &'p Func<'a>,
        seen: &mut FxHashSet<String>,
    ) -> Option<BTreeSet<String>> {
        if f.is_static() {
            return Some(BTreeSet::new());
        }
        // Overloads of one name and arity are distinct functions: key by the item too.
        let key = format!(
            "{}.{}/{}@{:x}",
            f.contract,
            f.name,
            f.params.len(),
            std::ptr::from_ref(f.item).addr()
        );
        if !seen.insert(key) {
            return Some(BTreeSet::new());
        }
        if f.item.body.is_none() || f.trusted {
            return None;
        }
        let mut out = BTreeSet::new();
        let mut all = false;
        let mut stmts: Vec<&'a Stmt<'a>> = vec![];
        if let Some(b) = &f.item.body {
            stmts.extend(b.stmts.iter());
        }
        // Modifier arguments run before the body, and may call functions that write state.
        let mod_args: Vec<&'a Expr<'a>> =
            f.item.header.modifiers.iter().flat_map(|m| m.arguments.exprs()).collect();
        for m in f.item.header.modifiers.iter() {
            if let Some(md) = self.prog.mod_scope(self.c, f).modifiers.get(m.name.last().as_str())
                && let Some(b) = &md.body
            {
                stmts.extend(b.stmts.iter());
            }
        }
        // calls in these bodies see their pointers, not the caller's
        let mut names = Self::fn_ptr_names(f.item);
        let mut hdr: Vec<&'a ast::VariableDefinition<'a>> =
            f.item.header.parameters.iter().chain(f.item.header.returns()).collect();
        for m in f.item.header.modifiers.iter() {
            if let Some(md) = self.prog.mod_scope(self.c, f).modifiers.get(m.name.last().as_str()) {
                names.extend(Self::fn_ptr_names(md));
                hdr.extend(md.header.parameters.iter());
            }
        }
        self.effect_frames.borrow_mut().push(names);
        self.walk_scope.borrow_mut().push(self.prog.mod_scope(self.c, f));
        for a in &mod_args {
            walk::sub_exprs(a, &mut |x| self.effects(x, &mut out, &mut all, seen));
        }
        let quiet = match self.prog.contract(&f.contract) {
            Some(owner) => self.quiet_initcode_locals(owner, &stmts, &hdr),
            None => FxHashSet::default(),
        };
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| self.effects(x, &mut out, &mut all, seen))
                });
                // `@custom:ghost x = e` updates write x
                for g in self.stmt_specs(s, "ghost") {
                    walk::sub_exprs(g.expr, &mut |x| self.effects(x, &mut out, &mut all, seen));
                }
                if let StmtKind::Assembly(a) = &s.kind {
                    yul::asm_effects(
                        &a.block,
                        &mut out,
                        &mut all,
                        self.lock_modset.get(),
                        &|i| self.akey(i),
                        &quiet,
                    );
                    if out.contains("__raw") {
                        out.extend(self.slot_taken.iter().cloned());
                    }
                }
            });
        }
        self.walk_scope.borrow_mut().pop();
        self.effect_frames.borrow_mut().pop();
        if all {
            return None;
        }
        let sret: Vec<String> = f
            .item
            .header
            .returns()
            .iter()
            .zip(self.ret_keys(f))
            .filter(|(p, _)| p.data_location == Some(ast::DataLocation::Storage))
            .map(|(_, k)| k)
            .collect();
        let al = self.alias_roots(&stmts, &sret);
        let out = Self::expand(out, &al);
        if out.contains("*") {
            return None;
        }
        Some(out)
    }

    // ---------------------------------------------------------------- lvalues
    /// The value at the base of an assignment target: evaluating it is no read of a hooked
    /// variable (see `read_check`), only its index expressions are.
    fn eval_target(&mut self, base: &'a Expr<'a>) -> R<Val> {
        self.hook_skip = Some(base.peel_parens());
        let r = self.eval(base);
        self.hook_skip = None;
        r
    }

    /// The `@custom:read-requires` hook of state variable `k` of the running contract, unless a
    /// local of its name holds it apart.
    fn read_hook(&self, k: &str) -> Option<&'p crate::prog::ReadHook<'a>> {
        let c = self.c;
        if c.read_hooks.is_empty() || self.env.contains_key(&Self::st_key(k)) {
            return None;
        }
        let sv = c.state.iter().find(|s| s.name == k && !s.ghost)?;
        c.read_hooks.iter().find(|h| h.decl == sv.span)
    }

    /// The hook of the variable that the index chain `e` (`v[i]..[j]`, or `v`) reads, following
    /// storage pointers to the location they were bound to.
    fn hook_root(&self, e: &'a Expr<'a>) -> Option<&'p crate::prog::ReadHook<'a>> {
        if self.c.read_hooks.is_empty() {
            return None;
        }
        let mut cur = e.peel_parens();
        for _ in 0..64 {
            match &cur.kind {
                ExprKind::Index(b, IndexKind::Index(Some(_))) => cur = b.peel_parens(),
                ExprKind::Ident(id) => {
                    if self.bound.iter().any(|b| b == id.as_str()) {
                        return None;
                    }
                    let k = self.key(id);
                    match self.aliases.get(&k) {
                        Some(t) => cur = t.peel_parens(),
                        None => return self.read_hook(&k),
                    }
                }
                _ => return None,
            }
        }
        None
    }

    /// A read of the hooked variable of `h` by code at `span`, at the index values `keys`
    /// (outermost first): its condition must hold in the current state with the binders bound
    /// to them, and for every value of the binders past them (a read of a whole mapping or
    /// array, or of an element of an outer level, reads every element under it).
    ///
    /// The condition is evaluated apart from the code around the read: in the state alone (the
    /// state variables, ghosts and constants, with no local and no storage pointer in scope),
    /// and every assumption its evaluation makes guards its own obligation only, never the code
    /// after the read. It must stay in the fragment `hook_cond` admits.
    fn read_check(
        &mut self,
        h: &'p crate::prog::ReadHook<'a>,
        keys: Vec<String>,
        span: Span,
    ) -> R<()> {
        let mut names: Vec<String> = h.binders.iter().map(|(n, _)| n.clone()).collect();
        self.hook_cond(h.body.expr, &mut names)?;
        let state = Self::storage_view(&self.env)
            .into_iter()
            .filter(|(k, _)| self.c.state.iter().any(|s| &s.name == k))
            .collect();
        let saved_env = std::mem::replace(&mut self.env, state);
        let saved_ptrs = self.ptr_state();
        self.set_ptr_state(Default::default());
        let saved_guard = self.guard.clone();
        let saved_skip = (self.hook_skip.take(), std::mem::take(&mut self.hook_keys));
        let mut decls = vec![];
        let mut guards = vec![];
        for (i, (name, ty)) in h.binders.iter().enumerate() {
            let t = match keys.get(i) {
                Some(k) => k.clone(),
                None => {
                    self.n += 1;
                    let sym = format!("|{name}!{}|", self.n);
                    decls.push(format!("({sym} {})", ty.sort()));
                    guards.extend(ty.range(&sym));
                    sym
                }
            };
            self.env.insert(name.clone(), Var { ty: ty.clone(), t, len: None });
            self.bound.push(name.clone());
        }
        self.quant_facts.push(vec![]);
        let b = self.eval_spec(h.body.expr);
        guards.extend(self.quant_facts.pop().unwrap_or_default());
        self.bound.truncate(self.bound.len() - h.binders.len());
        let r = b.map(|b| {
            let body = match &guards[..] {
                [] => b.t,
                _ => format!("(=> (and {}) {})", guards.join(" "), b.t),
            };
            let phi = if decls.is_empty() {
                body
            } else {
                format!("(forall ({}) {body})", decls.join(" "))
            };
            // Under the guard the evaluation extended: its assumptions are this check's.
            self.check(&phi, "read-requires does not hold at this read", span, Some(&h.body));
        });
        self.guard = saved_guard;
        self.env = saved_env;
        self.set_ptr_state(saved_ptrs);
        (self.hook_skip, self.hook_keys) = saved_skip;
        r
    }

    /// Whether read hook condition `e` (with `bound` the binders in scope) stays in the fragment
    /// a read hook may use: literals; binders, and the state variables, ghosts and constants of
    /// the contract by name; indexing, fields and `length`; the operators, `?:`, `==>` and
    /// quantifiers; and conversions to elementary types. It calls no function, reads nothing of
    /// the environment (`msg`, `block`, `this`, balances, code) and writes nothing, so its
    /// evaluation depends on the state alone.
    fn hook_cond(&self, e: &'a Expr<'a>, bound: &mut Vec<String>) -> R<()> {
        let no = |what: String| Err((e.span, format!("a @custom:read-requires condition {what}")));
        match &e.kind {
            ExprKind::Lit(..) => Ok(()),
            ExprKind::Ident(id) => {
                let n = id.as_str();
                // By the declaration the name resolves to where the hook is written (a base's
                // private variable keeps its own key where a derived contract reuses the name).
                let k = (!bound.iter().any(|b| b == n))
                    .then(|| {
                        self.prog.names.as_ref().and_then(|ns| self.resolve_at(ns, n, id.span))
                    })
                    .flatten()
                    .unwrap_or_else(|| n.to_string());
                let state = || {
                    !n.starts_with("__")
                        && self.c.state.iter().any(|s| {
                            (s.name == n || s.name == k) && (!s.ghost || s.ghost_decl.is_some())
                        })
                };
                if bound.iter().any(|b| b == n) || state() {
                    Ok(())
                } else {
                    no(format!(
                        "names only binders and the contract's state variables, ghosts and constants, not `{n}`"
                    ))
                }
            }
            ExprKind::Index(b, IndexKind::Index(Some(i))) => {
                self.hook_cond(b, bound)?;
                self.hook_cond(i, bound)
            }
            ExprKind::Member(b, m) => {
                if ["balance", "code", "codehash", "selector", "address"].contains(&m.as_str()) {
                    return no(format!("reads only state, not `.{m}`"));
                }
                self.hook_cond(b, bound)
            }
            ExprKind::Unary(op, x)
                if matches!(op.kind, UnOpKind::Not | UnOpKind::Neg | UnOpKind::BitNot) =>
            {
                self.hook_cond(x, bound)
            }
            ExprKind::Binary(l, _, r) => {
                self.hook_cond(l, bound)?;
                self.hook_cond(r, bound)
            }
            ExprKind::Ternary(c, a, b) => {
                self.hook_cond(c, bound)?;
                self.hook_cond(a, bound)?;
                self.hook_cond(b, bound)
            }
            ExprKind::Tuple(xs) if xs.len() == 1 => match xs[0].as_ref().unspan() {
                Some(x) => self.hook_cond(x, bound),
                None => no("has no empty tuple".into()),
            },
            ExprKind::Call(callee, args) => {
                let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                if !matches!(args.kind, ast::CallArgsKind::Unnamed(_)) {
                    return no("calls no function".into());
                }
                match &callee.kind {
                    // `a ==> b`, as the spec parser writes it.
                    ExprKind::Ident(f) if f.as_str() == "__implies" && argv.len() == 2 => {
                        self.hook_cond(argv[0], bound)?;
                        self.hook_cond(argv[1], bound)
                    }
                    // A quantifier, as the spec parser writes it.
                    ExprKind::Ident(f) if argv.len() == 1 && f.as_str().starts_with("__q") => {
                        let Some(q) = f.as_str()[3..]
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| self.prog.quants.get(i))
                        else {
                            return no("calls no function".into());
                        };
                        let n = bound.len();
                        bound.extend(q.binders.iter().map(|(_, x)| x.clone()));
                        let r = self.hook_cond(argv[0], bound);
                        bound.truncate(n);
                        r
                    }
                    ExprKind::Type(t)
                        if matches!(t.kind, ast::TypeKind::Elementary(_)) && argv.len() == 1 =>
                    {
                        self.hook_cond(argv[0], bound)
                    }
                    // The spec builtin `real` (see `call`).
                    ExprKind::Ident(f)
                        if f.as_str() == "real"
                            && argv.len() == 1
                            && !self.prog.declares("real") =>
                    {
                        self.hook_cond(argv[0], bound)
                    }
                    _ => {
                        no("calls no function (a conversion to an elementary type is no call)"
                            .into())
                    }
                }
            }
            ExprKind::Assign(..) | ExprKind::Delete(..) => no("writes nothing".into()),
            _ => no("reads state with operators and quantifiers only".into()),
        }
    }

    fn assign(&mut self, l: &'a Expr<'a>, v: Val) -> R<()> {
        match &l.peel_parens().kind {
            ExprKind::Ident(id) if self.aliases.contains_key(&self.key(id)) => {
                self.with_alias(&self.key(id), |s, t| s.assign(t, v))
            }
            ExprKind::Ident(id) => {
                let n = id.as_str().to_string();
                let k = self.key(id);
                let ty = self
                    .env
                    .get(&k)
                    .map(|x| x.ty.clone())
                    .ok_or((l.span, format!("assignment to unknown `{n}`")))?;
                if !Self::real_fits(&ty, &v) {
                    return Err((
                        l.span,
                        format!("`{n}` and the value assigned to it are not both rational"),
                    ));
                }
                self.check_stored_struct(l, &v, l.span)?;
                self.bind(&k, ty, v);
                Ok(())
            }
            ExprKind::Index(base, IndexKind::Index(Some(idx))) => {
                let b = self.eval_target(base)?;
                let mut i = self.eval_index(idx)?;
                if b.ty == Ty::Opaque && v.ty.has_real() {
                    return Err((l.span, "a rational value stored where no rational goes".into()));
                }
                if b.ty == Ty::Opaque {
                    // bytes written in place (see `bytes_store`)
                    self.creation_code.clear();
                    self.quiet_initcode.clear();
                    let nb = self.bytes_store(&b, &i, v, idx.span);
                    return self.assign(base, nb);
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
                let v = match &b.ty {
                    Ty::Map(_, el) | Ty::Arr(el, _) => Self::coerce(el, v),
                    _ => v,
                };
                if matches!(&b.ty, Ty::Map(_, el) | Ty::Arr(el, _) if !Self::real_fits(el, &v)) {
                    return Err((
                        l.span,
                        "the value stored and its place are not both rational".into(),
                    ));
                }
                let nb = Var {
                    ty: b.ty.clone(),
                    t: format!("(store {} {} {})", b.t, i.t, v.t),
                    len: b.len.clone(),
                };
                self.assign(base, nb)
            }
            ExprKind::Member(base, m) if m.name == sym::length => {
                if v.ty.has_real() {
                    return Err((l.span, "a rational value stored where no rational goes".into()));
                }
                let mut b = self.eval_target(base)?;
                b.len = Some(v.t);
                self.assign(base, b)
            }
            ExprKind::Member(base, m) => {
                let b = self.eval_target(base)?;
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
                if fields.iter().any(|(f, fty)| f == m.as_str() && !Self::real_fits(fty, &v)) {
                    return Err((
                        l.span,
                        format!("field `{m}` and the value stored are not both rational"),
                    ));
                }
                let mut vals = vec![];
                for (f, fty) in &fields {
                    vals.push(if f == m.as_str() {
                        v.clone()
                    } else {
                        self.field_var(sn, f, fty, &b.t)
                    });
                }
                let t = self.struct_term(sn, &fields, &vals);
                let nb = Var { ty: b.ty.clone(), t, len: None };
                self.assign(base, nb)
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
        // A spec is an expression of its own: the code being evaluated around it uses none of
        // its values (see `real_use_ok`).
        let stack = std::mem::take(&mut self.eval_stack);
        let r = self.eval(e);
        self.eval_stack = stack;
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
                        if matches!(&x.peel_parens().kind, ExprKind::Ident(i) if self.slocals.contains(&self.key(i)))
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
        self.env = saved_env;
        let ty = sv.ty.clone();
        Some(v.map(|v| Var { ty, ..v }))
    }

    /// The bytes of a constant bytes expression: a string or hex literal, or a constant
    /// initialized with one (`P`, `L.P`, a file-level constant). A constant's initializer
    /// names what it names where the constant is declared, so an alias (`Q = P` in `L`)
    /// resolves in the declaring contract, not in the running one.
    fn const_bytes(&self, e: &'a Expr<'a>, depth: usize) -> Option<Vec<u8>> {
        self.const_bytes_in(self.c, e, depth)
    }

    fn const_bytes_in(
        &self,
        owner: &'p Contract<'a>,
        e: &'a Expr<'a>,
        depth: usize,
    ) -> Option<Vec<u8>> {
        if depth > 8 {
            return None;
        }
        let shown = |s: &crate::prog::StateVar<'_>| crate::hir::Names::display(&s.name).to_string();
        // The initializer of the one declaration of `c` shown as `n`, when it is a constant: by
        // the name as the scanned contract sees it, never by a key of the code that runs now
        // (which may be another contract's), and none where `c` declares several of the name.
        let lookup = |c: &'p Contract<'a>, n: &str| {
            let mut found = c.state.iter().filter(|s| shown(s) == n);
            match (found.next(), found.next()) {
                (Some(s), None) if s.constant => s.init,
                _ => None,
            }
        };
        // Whether `i` names a variable where `e` is written, in `owner`: a variable of the code
        // that runs now (its environment), a state variable of `owner` (which need not be the
        // contract running, for a creation's initcode), or anything the compiler resolves to a
        // variable. Such a name is no contract and no constant.
        let var_of_owner = |i: &Ident, constants: bool| {
            self.env.contains_key(&self.key(i))
                || owner.state.iter().any(|s| (constants || !s.constant) && shown(s) == i.as_str())
        };
        let (owner, init) = match &e.peel_parens().kind {
            ExprKind::Lit(l, _) => {
                return match &l.kind {
                    LitKind::Str(_, b, _) => Some(b.as_byte_str().to_vec()),
                    _ => None,
                };
            }
            ExprKind::Ident(i) if !var_of_owner(i, false) => {
                let n = i.as_str();
                // A constant of the contract the expression is written in (its own, an
                // inherited one or a file-level one it sees). Only where that contract declares
                // nothing of the name, a file-level one: a declaration of the contract's that is
                // no single constant hides any file-level one of its name.
                if owner.state.iter().any(|s| shown(s) == n) {
                    (owner, lookup(owner, n)?)
                } else {
                    let free = self.prog.contract(FREE)?;
                    (free, lookup(free, n)?)
                }
            }
            ExprKind::Member(b, m) => match &b.peel_parens().kind {
                ExprKind::Ident(c)
                    if !var_of_owner(c, true)
                        && self
                            .prog
                            .names
                            .as_ref()
                            .is_none_or(|ns| ns.decl_of(c.span).is_none()) =>
                {
                    let decl = self.prog.contract(c.as_str())?;
                    (decl, lookup(decl, m.as_str())?)
                }
                _ => return None,
            },
            _ => return None,
        };
        self.const_bytes_in(owner, init, depth + 1)
    }

    /// The memory bytes locals of these statements that hold quiet initcode
    /// (`bytes memory p = abi.encodePacked(P, ..)`, `P` passing `quiet_initcode`), whose
    /// bytes nothing can change before an assembly `create` of `p`, which then runs no outside
    /// code. By name, so the name must be declared once, by that declaration alone (no parameter,
    /// return or assembly variable of the name), and no Solidity expression may mention it (an
    /// assignment, a write into it, a call it is passed to, another name for it). Every assembly
    /// block must leave memory outside the scratch space alone (`yul::asm_keeps_memory`) and
    /// assign no candidate.
    fn quiet_initcode_locals(
        &self,
        owner: &'p Contract<'a>,
        stmts: &[&'a Stmt<'a>],
        hdr: &[&'a ast::VariableDefinition<'a>],
    ) -> FxHashSet<String> {
        let mut quiet = FxHashSet::default();
        // every Solidity declaration by name: how many, and whether one is in memory.
        let mut decls: FxHashMap<String, (usize, bool)> = FxHashMap::default();
        let mut note = |v: &ast::VariableDefinition<'_>| {
            if let Some(n) = v.name {
                let d = decls.entry(n.as_str().to_string()).or_default();
                d.0 += 1;
                d.1 |= v.data_location == Some(ast::DataLocation::Memory);
            }
        };
        hdr.iter().for_each(|v| note(v));
        for s in stmts {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => note(v),
                StmtKind::DeclMulti(vs, _) => {
                    vs.iter().filter_map(|v| v.as_ref().unspan()).for_each(&mut note)
                }
                StmtKind::Try(t) => {
                    t.clauses.iter().flat_map(|c| c.args.iter()).for_each(&mut note)
                }
                _ => {}
            });
        }
        let mut mentioned: FxHashSet<String> = FxHashSet::default();
        let mut asm_ok = true;
        for s in stmts {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && let Some(n) = v.name
                    && v.data_location == Some(ast::DataLocation::Memory)
                    && let Some(i) = v.initializer.as_deref()
                    && let ExprKind::Call(callee, args) = &i.peel_parens().kind
                    && let ExprKind::Member(b, m) = &callee.peel_parens().kind
                    && matches!(&b.peel_parens().kind, ExprKind::Ident(a) if a.as_str() == "abi" && self.prog.global("abi"))
                    && m.as_str() == "encodePacked"
                    && let Some(first) = args.exprs().next()
                    && !walk::root(first).iter().any(|r| decls.contains_key(r))
                    && self.const_bytes_in(owner, first, 0).is_some_and(|p| quiet_initcode(&p))
                {
                    quiet.insert(n.as_str().to_string());
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| {
                        if let ExprKind::Ident(i) = &x.kind {
                            mentioned.insert(i.as_str().to_string());
                        }
                    })
                });
                if let StmtKind::Assembly(a) = &s.kind {
                    let sol_var = |n: &str| decls.get(n).map(|d| d.1);
                    asm_ok &= yul::asm_keeps_memory(&a.block, "", &sol_var);
                    let mut w = BTreeSet::new();
                    let mut all = false;
                    let key = |i: &Ident| i.as_str().to_string();
                    yul::asm_effects(
                        &a.block,
                        &mut w,
                        &mut all,
                        false,
                        &key,
                        &FxHashSet::default(),
                    );
                    mentioned.extend(w);
                    mentioned.extend(yul::asm_decls(&a.block));
                }
            });
        }
        if !asm_ok {
            return FxHashSet::default();
        }
        quiet.retain(|n| decls.get(n).is_some_and(|d| d.0 == 1) && !mentioned.contains(n));
        quiet
    }

    /// A contract (or library, interface) named `n`.
    fn contract_named(&self, n: &str) -> Option<&'p Contract<'a>> {
        self.prog.contract(n)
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
                // The named values are evaluated in source order, then placed by field name.
                let mut evaluated = vec![];
                for na in named.iter() {
                    evaluated.push((na.name.as_str(), self.eval(na.value)?));
                }
                for (f, _) in fields {
                    let Some(i) = evaluated.iter().position(|(name, _)| *name == f) else {
                        return Err((span, format!("missing field `{f}`")));
                    };
                    if evaluated[..i].iter().any(|(name, _)| *name == f) {
                        return Err((span, format!("duplicate field `{f}`")));
                    }
                    vals.push(evaluated[i].1.clone());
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
        let t = self.struct_term(n, fields, &vals);
        let v = Self::val(Ty::Struct(n.into()), t);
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
        let Some(cap) = self.alias_env.get(name).cloned() else {
            return f(self, t);
        };
        let mut saved = vec![];
        for (k, v) in cap {
            saved.push((
                k.clone(),
                self.env.insert(k.clone(), v),
                self.aliases.remove(&k),
                self.alias_env.remove(&k),
            ));
        }
        let r = f(self, t);
        for (k, v, a, ae) in saved {
            match v {
                Some(v) => self.env.insert(k.clone(), v),
                None => self.env.remove(&k),
            };
            if let Some(a) = a {
                self.aliases.insert(k.clone(), a);
            }
            if let Some(ae) = ae {
                self.alias_env.insert(k, ae);
            }
        }
        r
    }

    fn val(ty: Ty, t: impl Into<String>) -> Val {
        Var { ty, t: t.into(), len: None }
    }

    fn eval(&mut self, e: &'a Expr<'a>) -> R<Val> {
        self.eval_stack.push(e);
        let r = self.eval_inner(e);
        self.eval_stack.pop();
        if let Ok(v) = &r
            && v.ty == Ty::Real
        {
            if self.in_check {
                return Err((
                    e.span,
                    "a rational value in a @custom:check, which runs as an instrumented revert of code".into(),
                ));
            }
            if self.prog.declares("real") {
                return Err((e.span, "a rational value, while the code declares something named `real`: rational values are not supported then".into()));
            }
            if !Self::real_use_ok(e, self.eval_stack.last().copied()) {
                return Err((e.span, "a rational value used where no rational goes: only `+ - * /`, comparisons, `?:`, `old` and a rational ghost's update take one".into()));
            }
        }
        r
    }

    /// Whether the rational value of `e` may be used by `parent`, the expression whose evaluation
    /// asked for it (None at a spec's top): only as an operand of `parent` itself, in a place
    /// that takes a rational. The solver reads an integer where a rational is given (z3 converts
    /// it), so a rational reaching any other place (an index, also of an assignment's target, an
    /// argument, a cast, a hash) would be given a meaning of its own: it is refused. Where a value
    /// is stored, `assign` checks its type against the place's.
    fn real_use_ok(e: &'a Expr<'a>, parent: Option<&'a Expr<'a>>) -> bool {
        use BinOpKind::*;
        let is = |x: &Expr<'a>| std::ptr::eq(x, e);
        match parent.map(|p| &p.kind) {
            // A ghost update `x = e`.
            None => matches!(e.kind, ExprKind::Assign(..)),
            Some(ExprKind::Binary(l, op, r)) => {
                (is(l) || is(r))
                    && matches!(op.kind, Add | Sub | Mul | Div | Eq | Ne | Lt | Le | Gt | Ge)
            }
            Some(ExprKind::Unary(op, x)) => {
                is(x)
                    && matches!(
                        op.kind,
                        UnOpKind::Neg
                            | UnOpKind::PreInc
                            | UnOpKind::PostInc
                            | UnOpKind::PreDec
                            | UnOpKind::PostDec
                    )
            }
            Some(ExprKind::Ternary(_, a, b)) => is(a) || is(b),
            Some(ExprKind::Tuple(xs)) => {
                matches!(&xs[..], [x] if x.as_ref().unspan().is_some_and(|x| is(x)))
            }
            // The value stored, or the target's value a compound assignment reads.
            Some(ExprKind::Assign(l, _, r)) => is(l) || is(r),
            Some(ExprKind::Call(callee, args)) => {
                matches!(&callee.kind, ExprKind::Ident(i) if matches!(i.as_str(), "old" | "real"))
                    && args.exprs().any(is)
            }
            _ => false,
        }
    }

    fn eval_inner(&mut self, e: &'a Expr<'a>) -> R<Val> {
        // Whether this evaluation is no read of a hooked variable (see `hook_skip`).
        let skip = self.hook_skip.is_some_and(|x| std::ptr::eq(x, e));
        if skip {
            self.hook_skip = None;
        }
        match &e.kind {
            ExprKind::Lit(lit, sub) => self.lit(lit, *sub, e.span),
            ExprKind::Ident(id)
                if !self.bound.iter().any(|b| b == id.as_str())
                    && self.aliases.contains_key(&self.key(id)) =>
            {
                // A storage pointer reads its location where it is used.
                self.with_alias(&self.key(id), |s, t| {
                    if skip {
                        s.hook_skip = Some(t.peel_parens());
                    }
                    let r = s.eval(t);
                    s.hook_skip = None;
                    r
                })
            }
            ExprKind::Ident(id) => {
                let n = id.as_str();
                let k = self.key(id);
                self.check_raw_enum(&k, e.span)?;
                if let Some(v) = self.env.get(&k) {
                    let v = v.clone();
                    if !self.spec
                        && !self.bound.iter().any(|b| b == n)
                        && let Some(h) = self.read_hook(&k)
                    {
                        if skip {
                            self.hook_keys.clear();
                        } else {
                            self.read_check(h, vec![], e.span)?;
                        }
                    }
                    if matches!(v.ty, Ty::Struct(_)) && self.c.state.iter().any(|s| s.name == k) {
                        self.assume_stored_struct(e, &v, e.span)?;
                    }
                    return Ok(v);
                }
                if self.spec && RD_BUILTINS.contains(&n) {
                    return self.rd_read(n, e.span);
                }
                if self.spec && n == "result" {
                    if let [r] = &self.rets[..]
                        && let Some(v) = self.env.get(r)
                    {
                        return Ok(v.clone());
                    }
                    return Err((e.span, "`result` needs exactly one return value (name multiple returns and use the names)".into()));
                }
                let c = self.c;
                let cn = if c.state.iter().any(|s| s.name == k && s.constant) { &k } else { n };
                if let Some(v) = self.eval_const(c, cn, e.span) {
                    return v;
                }
                if let Some(v) = self.fn_ref(None, n, e.span)? {
                    return Ok(v);
                }
                // a spec of a library function inlined into a contract (a loop invariant of
                // the library's loop) may name the host contract's state.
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
            ExprKind::Assign(l, None, r) if matches!(&l.peel_parens().kind, ExprKind::Ident(i) if self.slocals.contains(&self.key(i))) =>
            {
                let ExprKind::Ident(i) = &l.peel_parens().kind else { unreachable!() };
                let name = i.as_str().to_string();
                let key = self.key(i);
                let cap;
                let target: &'a Expr<'a> = match &r.peel_parens().kind {
                    ExprKind::Ident(j) if self.aliases.contains_key(&self.key(j)) => {
                        let jk = self.key(j);
                        cap = self.alias_env.get(&jk).cloned();
                        self.aliases[&jk]
                    }
                    ExprKind::Ident(_) | ExprKind::Index(..) | ExprKind::Member(..) => {
                        cap = self.index_capture(r)?;
                        r
                    }
                    ExprKind::Call(..) => {
                        // a function returning a storage pointer we can follow
                        self.ret_alias = None;
                        self.eval_multi(r)?;
                        match self.ret_alias.take() {
                            Some((t, env)) => {
                                cap = Some(env);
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
                if let Some(old) = self.aliases.get(&key)
                    && !std::ptr::eq(*old, target)
                {
                    return Err((
                        e.span,
                        format!("storage pointer `{name}` is pointed at more than one location"),
                    ));
                }
                self.env.remove(&key);
                self.aliases.insert(key.clone(), target);
                match cap {
                    Some(c) => self.alias_env.insert(key.clone(), c),
                    None => self.alias_env.remove(&key),
                };
                self.with_alias(&key, |s, t| s.eval(t))
            }
            ExprKind::Assign(l, op, r) => {
                if matches!(l.peel_parens().kind, ExprKind::Tuple(_)) {
                    self.eval_multi(e)?;
                    return Ok(Self::val(Ty::Bool, "true"));
                }
                let v = match op {
                    None => {
                        let v = self.eval(r)?;
                        self.assign(l, v.clone())?;
                        v
                    }
                    Some(op) => {
                        // Solidity evaluates the right-hand side first, then the lvalue (its
                        // index once), then reads the old value and stores the result.
                        let rv = self.eval(r)?;
                        self.with_lvalue_pins(l, |s| {
                            let lv = s.eval(l)?;
                            let v = s.arith(op.kind, lv, rv, e.span)?;
                            s.assign(l, v.clone())?;
                            Ok(v)
                        })?
                    }
                };
                Ok(v)
            }
            ExprKind::Ternary(c, a, b) => {
                let cv = self.eval(c)?;
                if self.spec {
                    let av = self.eval(a)?;
                    let bv = self.eval(b)?;
                    let (av, bv) = if av.ty == Ty::Real || bv.ty == Ty::Real {
                        Self::widen_pair(av, bv)
                    } else {
                        (av, bv)
                    };
                    if (av.ty == Ty::Real) != (bv.ty == Ty::Real) {
                        return Err((
                            e.span,
                            "`?:` of a rational and a value that is no number".into(),
                        ));
                    }
                    return Ok(Var {
                        ty: av.ty.clone(),
                        t: format!("(ite {} {} {})", cv.t, av.t, bv.t),
                        len: None,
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
                Ok(Var { ty, t: format!("(ite {} {} {})", cv.t, av.t, bv.t), len: None })
            }
            ExprKind::Index(base, IndexKind::Index(Some(idx))) => {
                // An index chain of a hooked variable is one read, checked here at its
                // outermost index with every index value of the chain.
                // An element of a write's target or of a `delete` that is no such chain (a field's
                // array) is no read either: neither is its base.
                let hook = if self.spec { None } else { self.hook_root(e) };
                if hook.is_some() || skip {
                    self.hook_keys.clear();
                    self.hook_skip = Some(base.peel_parens());
                }
                let b = self.eval(base);
                let mut keys = vec![];
                if hook.is_some() || skip {
                    self.hook_skip = None;
                    keys = std::mem::take(&mut self.hook_keys);
                }
                let b = b?;
                let i = self.eval_index(idx)?;
                if let Some(h) = hook {
                    keys.push(match &b.ty {
                        Ty::Map(k, _) => Self::coerce(k, i.clone()).t,
                        _ => i.t.clone(),
                    });
                    if skip {
                        self.hook_keys = keys;
                    } else {
                        self.read_check(h, keys, e.span)?;
                    }
                }
                match &b.ty {
                    Ty::Map(k, v) => {
                        let i = Self::coerce(k, i);
                        let t = format!("(select {} {})", b.t, i.t);
                        let ty = (**v).clone();
                        if self.bound.is_empty()
                            && let Some(r) = ty.range(&t)
                        {
                            self.smt.send(&format!("(assert {r})\n"));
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
                            self.smt.send(&format!("(assert {r})\n"));
                        }
                        let out = Self::val(ty, t);
                        self.assume_stored_struct(e, &out, e.span)?;
                        Ok(out)
                    }
                    Ty::Opaque => {
                        // A byte of bytes, a function of their value (writes in place give the
                        // bytes a new value; see `assign`); an index past the length reverts.
                        let len = self.opaque_len(&b.t);
                        self.panic_unless(
                            &format!("(and (<= 0 {}) (< {} {len}))", i.t, i.t),
                            "bytes index may be out of bounds",
                            idx.span,
                        );
                        let t = self.bytes_at(&b.t, &i.t);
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
            ExprKind::Member(base, m) => self.member(e, base, m.as_str(), skip),
            ExprKind::Index(base, IndexKind::Range(lo, hi)) => {
                // A calldata/bytes slice: its contents are not tracked; it reverts unless
                // start <= end <= length.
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
                self.reverts_if(&format!("(not {ok})"));
                self.assume(&ok);
                let t = self.decl("slice", &Ty::Opaque);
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
            ExprKind::Delete(x) => self.with_lvalue_pins(x, |s| {
                // A write, no read.
                s.hook_skip = Some(x.peel_parens());
                let v = s.eval(x);
                s.hook_skip = None;
                let v = v?;
                let z = s.zero_var(&v.ty);
                s.assign(x, z)?;
                Ok(Self::val(Ty::Bool, "true"))
            }),
            ExprKind::Array(xs) => {
                // an inline array literal: a fresh memory T[n], T the elements' common type as
                // solc types it: a literal's smallest type, then the type every element
                // converts to implicitly, each element converted to it (a `bytesN` widens by
                // padding on the right). Elements of value types only.
                let mut vals = vec![];
                for x in xs.iter() {
                    vals.push(self.eval(x)?);
                }
                let mobile = |v: &Val| -> Option<Ty> {
                    if v.ty != Ty::Lit {
                        return Some(v.ty.clone());
                    }
                    let k: BigInt = v.t.parse().ok().or_else(|| {
                        v.t.strip_prefix("(- ")?
                            .strip_suffix(')')?
                            .parse::<BigInt>()
                            .ok()
                            .map(|k| -k)
                    })?;
                    let neg = k < BigInt::from(0);
                    let bits = if neg { (-k - 1u32).bits() + 1 } else { k.bits() };
                    if bits > 256 {
                        return None;
                    }
                    let w = (bits.div_ceil(8) * 8).max(8) as u16;
                    Some(if neg { Ty::Int(w) } else { Ty::Uint(w) })
                };
                // whether a value of type `from` converts implicitly to `to`.
                let converts = |from: &Ty, to: &Ty| match (from, to) {
                    (Ty::Uint(n), Ty::Uint(m))
                    | (Ty::Int(n), Ty::Int(m))
                    | (Ty::Bytes(n), Ty::Bytes(m)) => n <= m,
                    (Ty::Uint(n), Ty::Int(m)) => n < m,
                    (a, b) => {
                        a == b && matches!(a, Ty::Bool | Ty::Addr | Ty::Contract(_) | Ty::Enum(..))
                    }
                };
                let unsupported = || -> R<Val> {
                    Err((
                        e.span,
                        "unsupported array literal: its elements have no common value type".into(),
                    ))
                };
                let Some(first) = vals.first() else {
                    return Err((e.span, "empty array literal".into()));
                };
                let Some(mut el) = mobile(first) else { return unsupported() };
                for v in &vals {
                    let Some(t) = mobile(v) else { return unsupported() };
                    if converts(&t, &el) {
                        continue;
                    }
                    if !converts(&el, &t) {
                        return unsupported();
                    }
                    el = t;
                }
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
            LitKind::Str(_, bytes, _) => {
                // One constant per literal value, so the same literal evaluated twice (in the body
                // and in a spec, say) is the same term and hashes alike. A literal that fits a
                // `bytes32` is named by its hex, which `str_bytes` reads back; a longer one by an
                // index into its interned bytes, so naming it costs the same however long it is.
                let raw = bytes.as_byte_str();
                let t = if raw.len() <= 32 {
                    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                    format!("|str.{hex}|")
                } else {
                    let n = self.str_lits.len();
                    let i = *self.str_lits.entry(*bytes).or_insert(n);
                    format!("|strl.{i}|")
                };
                if self.declared_funs.insert(t.clone()) {
                    self.smt.send(&format!("(declare-const {t} {})\n", Ty::Opaque.sort()));
                    // Its length and bytes (the first 256 of a longer one).
                    let len = self.opaque_len(&t);
                    let byte = self.bytes_byte_fn();
                    let mut facts = format!("(assert (= {len} {}))\n", raw.len());
                    for (j, b) in raw.iter().take(256).enumerate() {
                        facts.push_str(&format!("(assert (= ({byte} {t} {j}) {b}))\n"));
                    }
                    self.smt.send(&facts);
                }
                Ok(Self::val(Ty::Opaque, t))
            }
            _ => Err((span, "unsupported literal".into())),
        }
    }

    fn unary(&mut self, e: &'a Expr<'a>, op: UnOpKind, x: &'a Expr<'a>) -> R<Val> {
        if matches!(op, UnOpKind::PreInc | UnOpKind::PostInc | UnOpKind::PreDec | UnOpKind::PostDec)
        {
            let k = if matches!(op, UnOpKind::PreInc | UnOpKind::PostInc) {
                BinOpKind::Add
            } else {
                BinOpKind::Sub
            };
            return self.with_lvalue_pins(x, |s| {
                let v = s.eval(x)?;
                let nv = s.arith(k, v.clone(), Self::val(Ty::Lit, "1"), e.span)?;
                s.assign(x, nv.clone())?;
                Ok(if op.is_prefix() { nv } else { v })
            });
        }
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
            UnOpKind::BitNot if v.ty == Ty::Real => {
                Err((e.span, "`~` of a rational value is not supported".into()))
            }
            UnOpKind::BitNot => match v.ty {
                Ty::Uint(n) | Ty::Bytes(n) => Ok(Self::val(
                    v.ty.clone(),
                    format!("(- {} {})", num(&(pow2(n as u32) - 1)), v.t),
                )),
                _ => Ok(Self::val(v.ty.clone(), format!("(- (- {}) 1)", v.t))),
            },
            UnOpKind::PreInc | UnOpKind::PostInc | UnOpKind::PreDec | UnOpKind::PostDec => {
                unreachable!()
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
                    let rv = self.eval(r)?;
                    let o = if op == And { "and" } else { "or" };
                    return Ok(Self::val(Ty::Bool, format!("({o} {} {})", lv.t, rv.t)));
                }
                // The RHS runs only under its short-circuit condition: fork its state from the
                // skipped path's, merged as an if statement's are, so writes the skipped RHS
                // does not run never survive into the proof state.
                let g0 = self.guard.clone();
                let env0 = self.env.clone();
                let p0 = self.ptr_state();
                let cond = if op == And { lv.t.clone() } else { format!("(not {})", lv.t) };
                self.assume(&cond);
                let rv = self.eval(r)?;
                let eval = (self.guard.clone(), self.env.clone());
                let p1 = self.ptr_state();
                self.guard = g0;
                self.env = env0;
                self.set_ptr_state(p0);
                self.assume(&format!("(not {cond})"));
                let skip = (self.guard.clone(), self.env.clone());
                if skip.0 == "false" {
                    self.set_ptr_state(p1);
                } else if eval.0 != "false" && !Self::same_ptrs(&p1, &self.ptr_state()) {
                    return Err((
                        e.span,
                        "storage pointer pointed at different locations on the branches of a short-circuit operator is not supported".into(),
                    ));
                }
                let (g, en) = self.merge(vec![skip, eval]);
                self.guard = g;
                self.env = en;
                let o = if op == And { "and" } else { "or" };
                Ok(Self::val(Ty::Bool, format!("({o} {} {})", lv.t, rv.t)))
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                let (a, b) = Self::widen_pair(a, b);
                if (a.ty == Ty::Real) != (b.ty == Ty::Real) {
                    return Err((
                        e.span,
                        "a rational compared with a value that is no number".into(),
                    ));
                }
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
                // Solidity folds an expression of literals exactly, as a rational: `(7 / 2) * 2`
                // is 7 and `-1 << 3` is -8.
                if !self.spec
                    && let Some((n, d)) = Self::lit_fold(e)
                {
                    if d != BigInt::from(1) {
                        return Err((
                            e.span,
                            "constant expression with a fractional value is not supported".into(),
                        ));
                    }
                    return Ok(Self::val(Ty::Lit, num(&n)));
                }
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                self.arith(op, a, b, e.span)
            }
        }
    }

    /// Rational arithmetic: `+`, `-`, `*` and `/`, an integer operand read as a rational. Division
    /// is exact, and `x / 0` is 0 (a definition, as in Lean and Isabelle: it makes no claim about
    /// any division, since nothing else is known of it). Every other operator is refused.
    fn real_arith(&mut self, op: BinOpKind, a: Val, b: Val, span: Span) -> R<Val> {
        use BinOpKind::*;
        if !self.spec {
            return Err((span, "rational arithmetic outside a spec".into()));
        }
        let (a, b) = Self::widen_pair(a, b);
        if a.ty != Ty::Real || b.ty != Ty::Real {
            return Err((span, "rational arithmetic on a value that is no number".into()));
        }
        let (x, y) = (a.t, b.t);
        let t = match op {
            Add => format!("(+ {x} {y})"),
            Sub => format!("(- {x} {y})"),
            Mul => format!("(* {x} {y})"),
            Div => format!("(ite (= {y} 0.0) 0.0 (/ {x} {y}))"),
            _ => {
                return Err((
                    span,
                    format!("operator {} on rational values is not supported", op.to_str()),
                ));
            }
        };
        Ok(Self::val(Ty::Real, t))
    }

    /// The exact value of an expression made of number literals only, as solc computes it:
    /// rational arithmetic (a numerator and a positive denominator in lowest terms), with `%`,
    /// shifts and bit operations on integers (bit operations in two's complement, `>>`
    /// rounding down). None for anything else, or values too large.
    fn lit_fold(e: &Expr<'_>) -> Option<(BigInt, BigInt)> {
        use num_traits::{Signed, ToPrimitive, Zero};
        fn norm(n: BigInt, d: BigInt) -> (BigInt, BigInt) {
            let (mut a, mut b) = (n.abs(), d.abs());
            while !b.is_zero() {
                let r = &a % &b;
                a = b;
                b = r;
            }
            let g = if a.is_zero() { BigInt::from(1) } else { a };
            let s = if d.is_negative() { BigInt::from(-1) } else { BigInt::from(1) };
            (s.clone() * n / &g, s * d / g)
        }
        let one = || BigInt::from(1);
        let int = |q: &(BigInt, BigInt)| (q.1 == BigInt::from(1)).then(|| q.0.clone());
        match &e.peel_parens().kind {
            ExprKind::Lit(lit, _) => match &lit.kind {
                LitKind::Number(n) => Some((n.to_string().parse().ok()?, one())),
                _ => None,
            },
            ExprKind::Unary(op, x) if op.kind == UnOpKind::Neg => {
                let (n, d) = Self::lit_fold(x)?;
                Some((-n, d))
            }
            ExprKind::Binary(l, op, r) => {
                use BinOpKind::*;
                let x = Self::lit_fold(l)?;
                let y = Self::lit_fold(r)?;
                let small = |v: BigInt| v.to_u32().filter(|k| *k <= 4096);
                let i = |v: BigInt| (v, BigInt::from(1));
                Some(match op.kind {
                    Add => norm(&x.0 * &y.1 + &y.0 * &x.1, &x.1 * &y.1),
                    Sub => norm(&x.0 * &y.1 - &y.0 * &x.1, &x.1 * &y.1),
                    Mul => norm(&x.0 * &y.0, &x.1 * &y.1),
                    Div if !y.0.is_zero() => norm(&x.0 * &y.1, &x.1 * &y.0),
                    // truncated, the sign of the dividend, as Rust's `%` on BigInt
                    Rem if !y.0.is_zero() => i(int(&x)? % int(&y)?),
                    Pow => {
                        let k = small(int(&y)?)?;
                        if x.0.abs() > x.1 && k > 1024 {
                            return None;
                        }
                        norm(num_traits::pow(x.0, k as usize), num_traits::pow(x.1, k as usize))
                    }
                    Shl => i(int(&x)? << small(int(&y)?)?),
                    // BigInt's >> rounds toward negative infinity, as solc's literal >> does
                    Shr => i(int(&x)? >> small(int(&y)?)?),
                    BitAnd => i(int(&x)? & int(&y)?),
                    BitOr => i(int(&x)? | int(&y)?),
                    BitXor => i(int(&x)? ^ int(&y)?),
                    _ => return None,
                })
            }
            _ => None,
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
            self.mem_escape_hit();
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
        if a.ty == Ty::Real || b.ty == Ty::Real {
            return self.real_arith(op, a, b, span);
        }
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
        // A signed (or negative) left operand: spec math is unbounded, so its bit operations
        // and left shifts must keep the sign rather than read it as a 256-bit word.
        let neg_ok = matches!(a.ty, Ty::Int(_))
            || matches!(b.ty, Ty::Int(_)) && matches!(op, BitAnd | BitOr | BitXor)
            || a.ty == Ty::Lit && a.t.starts_with("(-")
            || b.ty == Ty::Lit && b.t.starts_with("(-") && matches!(op, BitAnd | BitOr | BitXor);
        // The two's complement width that holds both operands: their own when typed.
        let width = |t: &Ty| match t {
            Ty::Int(n) => Some(*n),
            Ty::Uint(n) => Some(n + 1),
            _ => None,
        };
        let signed_bits = match (width(&a.ty), width(&b.ty)) {
            (Some(x), Some(y)) => x.max(y).min(256),
            _ => 256,
        };
        // the type code would compute in, which a spec's << still wraps at.
        let code_ty = if ty == Ty::Lit { Ty::Uint(256) } else { ty.clone() };
        let ty = if self.spec { Ty::Lit } else { ty };
        let signed_lit = ty == Ty::Lit && neg_ok;
        // exponent / shift amount small enough for the pow2 table even in (unbounded) spec math
        let small = |scale: u64| {
            b.ty.bounds()
                .is_some_and(|(lo, hi)| lo >= BigInt::from(0) && hi * scale < BigInt::from(256))
        };
        let signed = matches!(ty, Ty::Int(_));
        let (x, y) = (a.t, b.t.clone());
        let n = if signed_lit { signed_bits } else { 256 };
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
                    (Some(bx), Some(k))
                        if bx.bits() <= 1 || bx.bits() * u64::from(k) <= LITERAL_POW_BITS =>
                    {
                        num(&bx.pow(k))
                    }
                    (_, Some(k)) if k <= 8 => {
                        if k == 0 {
                            "1".into()
                        } else {
                            format!("(* {})", vec![x.as_str(); k as usize].join(" "))
                        }
                    }
                    (Some(bx), _)
                        if bx > BigInt::from(1)
                            && (&bx & (&bx - 1u32)) == BigInt::from(0)
                            && (!self.spec || small(bx.bits() - 1)) =>
                    {
                        // (2^j)^y = 2^(j*y); exact through the pow2 table (see ensure_pow2)
                        let j = bx.bits() - 1;
                        self.ensure_pow2();
                        format!("(|pow2| (* {j} {y}))")
                    }
                    (Some(bx), _)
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
                    _ => {
                        self.declare_fun("sv_pow", 2, "Int");
                        format!("(sv_pow {x} {y})")
                    }
                }
            }
            Shl | Shr | Sar => {
                // (* x 2^k) or (div x 2^k) for a literal k up to LITERAL_POW_BITS
                // (* x (|pow2| y)) or (div x (|pow2| y)) otherwise
                let k = y.parse::<u32>().ok().filter(|&k| u64::from(k) <= LITERAL_POW_BITS);
                match k {
                    Some(k) => {
                        let p = num(&pow2(k));
                        if op == Shl && signed_lit {
                            return Ok(Self::val(ty, format!("(* {x} {p})")));
                        }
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
                    // reads 2^256, which gives 0 (or -1 for negative x) for a word-sized x as the
                    // EVM does. A spec's integer is unbounded, so past that its >> is unknown.
                    None => {
                        self.ensure_pow2();
                        let p = format!("(|pow2| {y})");
                        if op == Shl && signed_lit {
                            let f = "sv_shl_signed";
                            self.declare_fun(f, 2, "Int");
                            return Ok(Self::val(ty, format!("({f} {x} {y})")));
                        }
                        if op == Shl {
                            let (lo, hi) =
                                code_ty.bounds().unwrap_or((BigInt::from(0), pow2(256) - 1));
                            return Ok(Self::val(
                                ty,
                                self.wrapr(&code_ty, &format!("(* {x} {p})"), &lo, &hi),
                            ));
                        }
                        // floor(x / 2^y) of literals, computed at any y
                        if let (Ok(bx), Ok(k)) = (x.parse::<BigInt>(), y.parse::<u64>()) {
                            return Ok(Self::val(ty, num(&(bx >> k))));
                        }
                        if self.spec || a.ty.bounds().is_none() {
                            // (ite (and (<= 0 y) (or (< y 256) (and (<= (- 2^256) x) (< x 2^256))))
                            //   (div x (|pow2| y))
                            //   (sv_shr x y))
                            let f = "sv_shr";
                            self.declare_fun(f, 2, "Int");
                            let w = num(&pow2(256));
                            return Ok(Self::val(
                                ty,
                                format!(
                                    "(ite (and (<= 0 {y}) (or (< {y} 256) (and (<= (- {w}) {x}) (< {x} {w})))) (div {x} {p}) ({f} {x} {y}))"
                                ),
                            ));
                        }
                        return Ok(Self::val(ty, format!("(div {x} {p})")));
                    }
                }
            }
            BitAnd | BitOr | BitXor => {
                let n = match ty {
                    Ty::Uint(n) | Ty::Bytes(n) => n,
                    Ty::Lit => n,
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
                let r = format!("(bv2nat ({bv} {bx} {by}))");
                if signed_lit {
                    // two's complement in n bits, read back as a signed value
                    let r = self.def("bit", "Int", &r);
                    let h = num(&pow2(n as u32 - 1));
                    let w = num(&pow2(n as u32));
                    return Ok(Self::val(ty, format!("(ite (>= {r} {h}) (- {r} {w}) {r})")));
                }
                return Ok(Self::val(ty, r));
            }
            _ => return Err((span, format!("unsupported operator {op:?}"))),
        };
        self.fit(Self::val(ty, t), span)
    }

    /// Member `m` of `base`. `skip`: the evaluation is no read of a hooked variable (a write's
    /// target or a `delete`), and neither is that of the base of a field.
    fn member(&mut self, e: &'a Expr<'a>, base: &'a Expr<'a>, m: &str, skip: bool) -> R<Val> {
        if m == "selector" {
            // a function selector: an opaque bytes4 constant per named function
            // Only a function named outright (`f`, `C.f`, `this.f`) has the constant of its name.
            // Any other base holds a function (a variable, a field, an element): reading it reads
            // what holds it (and its hooks), and the selector is that of whatever function it
            // holds, which no name gives.
            // Whether `i` names a variable here: a local, parameter or state variable, a storage
            // pointer (whose aliases are kept apart from the environment), a binder, or (keyed by
            // the compiler's names) any variable the compiler resolves it to. Over-approximated,
            // since a variable taken for a function's name would read nothing.
            let var = |s: &Self, i: &Ident| {
                let k = s.key(i);
                let n = i.as_str();
                let shown = |m: &String| crate::hir::Names::display(m) == n;
                s.env.contains_key(&k)
                    || s.aliases.contains_key(&k)
                    || s.alias_env.contains_key(&k)
                    || s.slocals.contains(&k)
                    || s.aliases.keys().any(shown)
                    || s.alias_env.keys().any(shown)
                    || s.slocals.iter().any(shown)
                    || s.bound_name(n)
                    || s.prog.names.as_ref().is_some_and(|ns| ns.decl_of(i.span).is_some())
            };
            let key = match &base.kind {
                ExprKind::Member(b2, f) => match &b2.kind {
                    // `this.f` and `super.f` name functions of the contract, unless the compiler
                    // resolves the name to a variable.
                    ExprKind::Ident(c)
                        if matches!(c.as_str(), "this" | "super")
                            && self
                                .prog
                                .names
                                .as_ref()
                                .is_none_or(|ns| ns.decl_of(c.span).is_none()) =>
                    {
                        Some(format!("sel.{}.{}", c.as_str(), f.as_str()))
                    }
                    ExprKind::Ident(c)
                        if !var(self, c) && self.contract_named(c.as_str()).is_some() =>
                    {
                        Some(format!("sel.{}.{}", c.as_str(), f.as_str()))
                    }
                    _ => None,
                },
                ExprKind::Ident(f) if !var(self, f) => {
                    Some(format!("sel.{}.{}", self.c.name, f.as_str()))
                }
                _ => None,
            };
            if let Some(k) = key {
                return Ok(self.named_const(&k, &Ty::Bytes(32)));
            }
            self.eval(base)?;
            return Ok(self.fresh_var("selector", &Ty::Bytes(32)));
        }
        // `E.m` or `C.E.m` of the enum the compiler resolves `E` or `C.E` to.
        if let Some(r) = self.prog.type_at(base.span)
            && r.kind == crate::hir::TypeKind::Enum
        {
            let en = r.key.clone();
            return match enum_index(self.prog, &en, m) {
                Some(i) => Ok(Self::val(Ty::Lit, i.to_string())),
                None => Err((e.span, format!("enum `{en}` has no member `{m}`"))),
            };
        }
        if let ExprKind::Member(b2, en) = &base.kind {
            // `C.Enum.Variant`
            if let ExprKind::Ident(cn) = &b2.kind
                && self.contract_named(cn.as_str()).is_some()
                && self.prog.enums.contains_key(en.as_str())
                && let Some(idx) = enum_index(self.prog, en.as_str(), m)
            {
                return Ok(Self::val(Ty::Lit, idx.to_string()));
            }
        }
        if let ExprKind::Ident(b) = &base.kind {
            let key = format!("{}.{m}", b.as_str());
            // The environment's `msg.sender`, `block.timestamp` and the rest are the globals'
            // members: where the code declares something of the global's name, the use may mean
            // that declaration (`Program::global`), which no key of the environment tells apart.
            if matches!(b.as_str(), "msg" | "block" | "tx") && !self.prog.global(b.as_str()) {
                return Err((
                    e.span,
                    format!("`{b}` names a declaration of the code, so `{b}.{m}` is not supported"),
                ));
            }
            if let Some(v) = self.env.get(&key) {
                return Ok(v.clone());
            }
            if !self.bound_name(b.as_str())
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
            if let Some(k) = self.prog.enums.get(b.as_str()) {
                let _ = k;
                // enum member: find index
                let idx = enum_index(self.prog, b.as_str(), m).unwrap_or(0);
                return Ok(Self::val(Ty::Lit, idx.to_string()));
            }
        }
        if let ExprKind::TypeCall(t) = &base.kind {
            if m == "interfaceId" {
                let n = match &t.kind {
                    ast::TypeKind::Custom(p) => p.last().as_str().to_string(),
                    _ => "?".into(),
                };
                // The id the compiler computes for the interface this names, as the integer of
                // its 4 bytes.
                if let Some(id) = self.prog.names.as_ref().and_then(|ns| ns.interface_id(t.span)) {
                    return Ok(Self::val(Ty::Bytes(32), id.to_string()));
                }
                // Declarations of one interface name in several files may have different ids.
                if self.prog.shared_interfaces.contains(&n) {
                    return Err((
                        e.span,
                        format!("`type({n}).interfaceId` of an interface several files declare"),
                    ));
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
            // `@custom:read-exempt`: reading this field of an element is no read; nor is the base
            // of a field a write targets or deletes.
            let exempt = skip
                || (!self.spec
                    && self.hook_root(base).is_some_and(|h| h.exempt.iter().any(|f| f == m)));
            let b = if exempt { self.eval_target(base)? } else { self.eval(base)? };
            if let Ty::Struct(sn) = &b.ty {
                let fty = self
                    .prog
                    .struct_fields(sn)
                    .and_then(|fs| fs.iter().find(|(f, _)| f == m))
                    .map(|(_, t)| t.clone())
                    .ok_or((e.span, format!("struct `{sn}` has no field `{m}`")))?;
                let fv = self.field_var(sn, m, &fty, &b.t);
                if self.bound.is_empty()
                    && let Some(r) = fty.range(&fv.t)
                {
                    self.smt.send(&format!(
                        "(assert {r})
"
                    ));
                }
                return Ok(fv);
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
            if let Some(bal) = self.env.get("__balance").cloned() {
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
            && let Some(ep) = self.env.get("__code_epoch").cloned()
        {
            // the code at an address is a function of the address and the code epoch
            let b = self.eval(base)?;
            let f = format!("sv_{m}");
            self.declare_fun(&f, 2, "Int");
            let t = format!("({f} {} {})", b.t, ep.t);
            if m == "code" {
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

    /// Orders a call's arguments by the parameter names of the declaration the callee names
    /// statically (before virtual dispatch), not those of the override which runs. Without the
    /// compiler's resolution, named arguments are refused rather than placed by the override.
    fn order_call_args<T>(
        &self,
        callee: Span,
        f: &Func<'a>,
        args: &ast::CallArgs<'_>,
        skip: usize,
        items: Vec<T>,
        span: Span,
    ) -> R<Vec<T>> {
        if !matches!(args.kind, ast::CallArgsKind::Named(_)) {
            return Ok(items);
        }
        let params = self.prog.names.as_ref().and_then(|ns| ns.callee_params(callee)).ok_or((
            span,
            format!(
                "named arguments for `{}` need the compiler's resolution of the callee",
                f.name
            ),
        ))?;
        order_named_params(params, args, skip, items, &f.name, span)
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
                // The receiver runs before the options (`r().call{gas: g()}`), and a variable
                // receiver is read before them (`h.f{gas: g()}()` where `g` writes `h`): leave
                // them to the member call, which evaluates them right after it. A contract,
                // library or type name has no value to read.
                if let ExprKind::Member(base, _) = &c.kind
                    && match &base.kind {
                        ExprKind::Ident(id) => {
                            self.env.get(&self.key(id)).is_some_and(|v| !matches!(v.ty, Ty::Fn(_)))
                        }
                        _ => true,
                    }
                {
                    self.pending_opts = Some(opts);
                    self.call_value = None;
                } else {
                    self.pending_opts = None;
                    self.call_value = self.eval_call_opts(opts)?;
                }
                &**c
            }
            _ => {
                self.call_value = None;
                callee
            }
        };
        match &callee.kind {
            ExprKind::Ident(id)
                if self.env.get(&self.key(id)).is_some_and(|v| matches!(v.ty, Ty::Fn(_))) =>
            {
                let k = self.key(id);
                // Calling a stored function pointer reads the variable that holds it.
                if !self.spec
                    && !self.bound.iter().any(|b| b == id.as_str())
                    && let Some(h) = self.read_hook(&k)
                {
                    self.read_check(h, vec![], callee.span)?;
                }
                let v = self.env[&k].clone();
                if matches!(args.kind, ast::CallArgsKind::Named(_)) {
                    return Err((
                        e.span,
                        "named arguments on a call through a function pointer are not supported"
                            .into(),
                    ));
                }
                self.call_ptr(e, v, &argv)
            }
            ExprKind::Ident(id) => {
                let n = id.as_str();
                // A global's meaning only where the call means the global (`calls_global`):
                // otherwise the call is resolved as code below, or refused where which one it
                // means is not known. The spec language's own names (`old`, `real`, `__`) decide
                // for themselves.
                let global =
                    self.calls_global(n) || n == "old" || n == "real" || n.starts_with("__");
                // A declared global's name runs the code it names only where the compiler
                // resolves the call to a function of the code; anything else (a struct
                // constructor, an out-of-scope declaration, a spec's call, name mode) is refused.
                if !global
                    && GLOBAL_FNS.contains(&n)
                    && self.prog.names.as_ref().is_none_or(|ns| ns.callee(callee.span).is_none())
                {
                    return Err((
                        e.span,
                        format!(
                            "`{n}` is a builtin and also a name the code declares, and which one this call means is not known"
                        ),
                    ));
                }
                match if global { n } else { "" } {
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
                        // A return variable has no value of the caller's before the call: old(r)
                        // would read its zero initial value, which is never what is meant.
                        let mut ret = None;
                        walk::sub_exprs(argv[0], &mut |x| {
                            if let ExprKind::Ident(i) = &x.kind
                                && ret.is_none()
                                && self.rets.contains(&self.vkey_id(i))
                                && !self.bound.iter().any(|b| b == i.as_str())
                            {
                                ret = Some((x.span, i.as_str().to_string()));
                            }
                        });
                        if let Some((sp, r)) = ret {
                            return Err((
                                sp,
                                format!(
                                    "`old()` of return variable `{r}`, which has no value before the call: write `{r}` for its value on return"
                                ),
                            ));
                        }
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
                    // The spec builtin, unless the code declares something of its name, which the
                    // call may then mean.
                    "real"
                        if self.spec
                            && argv.len() == 1
                            && matches!(args.kind, ast::CallArgsKind::Unnamed(_))
                            && !self.prog.declares("real") =>
                    {
                        if self.in_check {
                            return Err((
                                e.span,
                                "`real` is proof-only, and a @custom:check runs as an instrumented revert of code".into(),
                            ));
                        }
                        let a = self.eval(argv[0])?;
                        let what = a.ty.name();
                        let r = Self::coerce(&Ty::Real, a);
                        if r.ty != Ty::Real {
                            return Err((
                                e.span,
                                format!("real() of a value of type {what}, which is no integer"),
                            ));
                        }
                        return Ok(vec![r]);
                    }
                    "__implies" => {
                        let a = self.eval(argv[0])?;
                        let b = self.eval(argv[1])?;
                        return Ok(vec![Self::val(Ty::Bool, format!("(=> {} {})", a.t, b.t))]);
                    }
                    "keccak256" => return Ok(vec![self.keccak_solidity(&argv)?]),
                    "sha256" | "ripemd160" => {
                        // a staticcall to a precompile, which replaces the return data
                        self.rd_note(None);
                        let (kind, mut vals) = self.hash_args(&argv)?;
                        let ty = Ty::Uint(256);
                        // encoded after every argument ran (see `encoded_after_args`)
                        if kind != "raw"
                            && argv.len() == 1
                            && self.encode_writes(argv[0])
                            && !self.encoded_after_args(&argv, &kind, &mut vals)?
                        {
                            let t = self.decl("hash", &ty);
                            return Ok(vec![Self::val(ty, t)]);
                        }
                        let t = self.hash_flat(n, &kind, &vals);
                        if self.bound.is_empty() {
                            self.smt.send(&format!("(assert {})\n", ty.range(&t).unwrap()));
                        }
                        return Ok(vec![Self::val(ty, t)]);
                    }
                    "ecrecover" => {
                        self.rd_note(None);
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
                    "selfdestruct" if argv.len() == 1 => {
                        // Moves this contract's whole balance to the beneficiary, running none of
                        // its code, and halts the transaction's frame successfully (EIP-6780: the
                        // code stays, unless the contract was created in this transaction).
                        // Halting is returning only in the body of the function verified, where
                        // nothing (an inlining caller, a modifier, a loop) runs after it, and the
                        // caller reads no return values; and only in an external one, which no
                        // code of this contract calls and summarizes as returning: elsewhere it
                        // is refused.
                        if !self.halt_ok
                            || self.depth != 0
                            || self.in_ctor
                            || self.frames.len() != 1
                            || !self.loops.is_empty()
                            || !self.rets.is_empty()
                            || self.cur.last().is_none_or(|c| c.is_empty())
                            || self.in_library()
                        {
                            return Err((
                                e.span,
                                "`selfdestruct` is modelled only in the body of the external function verified, outside loops and modifiers, without return values"
                                    .into(),
                            ));
                        }
                        let to = self.eval(argv[0])?;
                        if let (Some(bal), Some(this)) =
                            (self.env.get("__balance").cloned(), self.env.get("this").cloned())
                        {
                            let emptied = format!("(store {} {} 0)", bal.t, this.t);
                            let moved = format!(
                                "(store {emptied} {} (+ (select {emptied} {}) (select {} {})))",
                                to.t, to.t, bal.t, this.t
                            );
                            self.bind("__balance", bal.ty.clone(), Self::val(bal.ty, moved));
                        }
                        let st = (self.guard.clone(), self.unwound(0));
                        self.frames.last_mut().unwrap().exits.push(st);
                        self.guard = "false".into();
                        return Ok(vec![]);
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
                let hk = self.prog.hir_struct(id.span);
                if let Some(k) = match hk {
                    Some(k) => k,
                    None => self.prog.struct_named(&self.c.lin, callee),
                } && let Some(fields) = self.prog.struct_fields(&k).cloned()
                {
                    return Ok(vec![self.mk_struct(&k, &fields, args, e.span)?]);
                }
                if self.prog.contract(n).is_some() {
                    let v = self.eval(argv[0])?;
                    return Ok(vec![Self::val(Ty::Contract(n.into()), v.t)]);
                }
                if let Some(en) = self.prog.enum_named(callee) {
                    let v = self.eval(argv[0])?;
                    let ty = Ty::Enum(en.clone(), self.prog.enums[&en]);
                    self.panic_unless(
                        &ty.range(&v.t).unwrap(),
                        "enum conversion out of range",
                        e.span,
                    );
                    return Ok(vec![Self::val(ty, v.t)]);
                }
                let c = self.c;
                let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                if let Some(f) = self.pick_resolved(&c.funcs, n, &vals, id.span) {
                    let argv = self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                    let vals = self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
                    let caps = self.storage_arg_caps(f, &argv, e.span)?;
                    let rets = self.internal_call(c, f, vals, e.span, false)?;
                    self.write_back_storage_params(f, &argv, &caps, e.span)?;
                    return Ok(rets);
                }
                // a file-level (free) function
                let free = self.prog.contract(FREE);
                let Some((lib, f)) =
                    free.and_then(|l| Some((l, self.pick_resolved(&l.funcs, n, &vals, id.span)?)))
                else {
                    let overloads = c
                        .funcs
                        .iter()
                        .chain(free.map(|l| &l.funcs[..]).unwrap_or(&[]))
                        .filter(|f| f.name == n && f.params.len() == vals.len())
                        .count();
                    if overloads > 1 {
                        return Err((
                            e.span,
                            format!(
                                "cannot tell the overloads of `{n}` apart: their parameter types differ only in what the verifier erases (user-defined value types, `string` and `bytes`)"
                            ),
                        ));
                    }
                    return Err((e.span, format!("unknown function `{n}`")));
                };
                let argv = self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                let vals = self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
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
                        let mut lens = vec![];
                        for a in &argv {
                            let n = self.eval(a)?;
                            self.alloc_limit(&n.t, 1);
                            lens.push(n.t);
                        }
                        let t = self.decl("newbytes", &Ty::Opaque);
                        // fresh bytes of the length asked for
                        if let [n] = &lens[..]
                            && self.bound.is_empty()
                        {
                            let len = self.opaque_len(&t);
                            self.smt.send(&format!("(assert (= {len} {n}))\n"));
                        }
                        Ok(vec![Self::val(Ty::Opaque, t)])
                    }
                    ast::TypeKind::Custom(p) => {
                        // contract creation: its constructor is outside code that may call back
                        // in, like any external call; the result is a fresh address
                        let cn = p.last().as_str().to_string();
                        for a in &argv {
                            self.eval(a)?;
                        }
                        if self.try_call == Some(e.span) {
                            self.try_checkpoint = Some(TryCheckpoint {
                                guard: self.guard.clone(),
                                env: self.env.clone(),
                                ptrs: self.ptr_state(),
                            });
                        }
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
                            self.rd_note(None);
                            let r = self.fresh_var("created", &ty);
                            // `new` reverts where the creation fails
                            self.assume(&format!("(not (= {} 0))", r.t));
                            self.created(&r.t, &cn);
                            return Ok(vec![r]);
                        }
                        let r = self.external_call(vec![ty], false, e.span)?;
                        self.assume(&format!("(not (= {} 0))", r[0].t));
                        if self.contract_named(&cn).is_some() {
                            self.created(&r[0].t, &cn);
                        }
                        Ok(r)
                    }
                    _ => Err((e.span, "unsupported `new`".into())),
                }
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                // Take this call's options before anything evaluates its receiver or arguments:
                // a nested member call there (`h.f{gas: 1}(x.g())`) must not see them.
                let opts = self.pending_opts.take();
                let value = self.call_value.take();
                if let ExprKind::Ident(b) = &base.kind
                    && opts.is_none()
                {
                    let bn = b.as_str();
                    if let Some(f) = self.base_call_target(callee.span, bn) {
                        // `Base.f(..)`: Base's own f, not the override that a bare `f` runs.
                        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                        let argv = self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                        let vals = self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
                        let c = self.c;
                        let caps = self.storage_arg_caps(f, &argv, e.span)?;
                        let rets = self.internal_call(c, f, vals, e.span, false)?;
                        self.write_back_storage_params(f, &argv, &caps, e.span)?;
                        return Ok(rets);
                    }
                    if bn == "super" {
                        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                        let f = self
                            .super_target(m, &vals, callee.span)
                            .ok_or((e.span, format!("cannot resolve `super.{m}` here")))?;
                        let argv = self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                        let vals = self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
                        let c = self.c;
                        let caps = self.storage_arg_caps(f, &argv, e.span)?;
                        let rets = self.internal_call(c, f, vals, e.span, false)?;
                        self.write_back_storage_params(f, &argv, &caps, e.span)?;
                        return Ok(rets);
                    }
                    if bn == "abi" && self.prog.global(bn) && m == "encodePacked" {
                        // The packed bytes, a function of the values (see `packed_bytes`). A
                        // reference argument is encoded from memory after every argument ran,
                        // so when one may write, the bytes are of nothing known.
                        let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                        let refs = vals
                            .iter()
                            .any(|v| matches!(v.ty, Ty::Opaque | Ty::Arr(..) | Ty::Struct(_)));
                        let mut t = match self.packed_bytes(&vals) {
                            Some(p) if !(refs && self.encode_writes(e)) => p,
                            _ => self.decl("abi", &Ty::Opaque),
                        };
                        // A constant initcode prefix that runs no outside code (`quiet_initcode`):
                        // its bytes are named by a symbol, which a binding keeps.
                        if !self.spec
                            && self.bound.is_empty()
                            && argv
                                .first()
                                .and_then(|a| self.const_bytes(a, 0))
                                .is_some_and(|p| quiet_initcode(&p))
                        {
                            if t.starts_with('(') {
                                let s = self.decl("abi", &Ty::Opaque);
                                self.assume(&format!("(= {s} {t})"));
                                t = s;
                            }
                            self.quiet_initcode.insert(t.clone());
                        }
                        return Ok(vec![Self::val(Ty::Opaque, t)]);
                    }
                    if bn == "abi" && self.prog.global(bn) {
                        // Named `abi.decode({types: T, data: d})` binds its two parameters by name.
                        let argv: Vec<&'a Expr<'a>> = if m == "decode"
                            && matches!(args.kind, ast::CallArgsKind::Named(_))
                        {
                            let ast::CallArgsKind::Named(named) = &args.kind else {
                                unreachable!()
                            };
                            if named.len() != 2 || argv.len() != 2 {
                                return Err((
                                    e.span,
                                    "named abi.decode arguments do not match its parameters".into(),
                                ));
                            }
                            let mut order = Vec::with_capacity(2);
                            for param in ["data", "types"] {
                                let Some(i) = named.iter().position(|a| a.name.as_str() == param)
                                else {
                                    return Err((
                                        e.span,
                                        format!("named abi.decode has no argument for `{param}`"),
                                    ));
                                };
                                if order.contains(&i) {
                                    return Err((
                                        e.span,
                                        format!("named abi.decode repeats `{param}`"),
                                    ));
                                }
                                order.push(i);
                            }
                            let mut slots: Vec<Option<&'a Expr<'a>>> =
                                argv.into_iter().map(Some).collect();
                            order
                                .into_iter()
                                .map(|i| slots[i].take().expect("validated abi.decode argument"))
                                .collect()
                        } else {
                            argv
                        };
                        // the encoded bytes of abi.decode, as a term
                        let mut decode_src: Option<String> = None;
                        // and their length, when they are bytes
                        let mut decode_len: Option<String> = None;
                        for (ai, a) in
                            argv.iter().enumerate().take(if m == "decode" { 1 } else { argv.len() })
                        {
                            // function references (encodeCall's target) and types are not values
                            let fref = (m == "encodeCall" && ai == 0)
                                || match &a.peel_parens().kind {
                                    ExprKind::Type(_) => true,
                                    ExprKind::Member(b, _) => {
                                        matches!(&b.kind, ExprKind::Ident(i) if self.contract_named(i.as_str()).is_some() && !self.bound_name(i.as_str()))
                                    }
                                    ExprKind::Ident(i) => {
                                        !self.bound_name(i.as_str())
                                            && self.c.funcs.iter().any(|f| f.name == i.as_str())
                                    }
                                    _ => false,
                                };
                            if !fref {
                                if m == "decode" && ai == 0 {
                                    let v = self.eval(a)?;
                                    if v.ty == Ty::Opaque {
                                        decode_len = Some(
                                            v.len.clone().unwrap_or_else(|| self.opaque_len(&v.t)),
                                        );
                                    }
                                    if v.ty.sort() == "Int" {
                                        decode_src = Some(v.t);
                                    }
                                } else {
                                    self.eval_multi(a)?;
                                }
                            }
                        }
                        if m == "decode" && argv.len() == 2 {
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
                                let hs = self.prog.hir_struct(te.span);
                                let named = self.prog.type_named_at(te.span).filter(|t| {
                                    matches!(t, Ty::Struct(_) | Ty::Enum(..) | Ty::Contract(_))
                                });
                                let ty = match &te.kind {
                                    ExprKind::Type(t) => self.ty_of_decl(t),
                                    // the type the compiler resolves the name to
                                    ExprKind::Ident(_) if self.prog.type_at(te.span).is_some() => {
                                        match named {
                                            Some(t) => t,
                                            None => {
                                                return Err((
                                                    te.span,
                                                    "unsupported type in abi.decode".into(),
                                                ));
                                            }
                                        }
                                    }
                                    ExprKind::Ident(_) if matches!(hs, Some(Some(_))) => {
                                        Ty::Struct(hs.flatten().unwrap())
                                    }
                                    ExprKind::Ident(i)
                                        if hs.is_none()
                                            && !self.prog.hir_qualified.contains(i.as_str())
                                            && self.prog.struct_fields(i.as_str()).is_some() =>
                                    {
                                        Ty::Struct(i.as_str().into())
                                    }
                                    ExprKind::Ident(i)
                                        if self.contract_named(i.as_str()).is_some() =>
                                    {
                                        Ty::Contract(i.as_str().into())
                                    }
                                    ExprKind::Ident(i)
                                        if self.prog.enums.contains_key(i.as_str()) =>
                                    {
                                        Ty::Enum(i.as_str().into(), self.prog.enums[i.as_str()])
                                    }
                                    _ => {
                                        return Err((
                                            te.span,
                                            "unsupported type in abi.decode".into(),
                                        ));
                                    }
                                };
                                if let Ty::Struct(sn) = &ty {
                                    // struct fields get their ranges
                                    let fields =
                                        self.prog.struct_fields(sn).cloned().unwrap_or_default();
                                    let mut ts = vec![];
                                    for (f, fty) in &fields {
                                        ts.push(self.fresh_var(f, fty));
                                    }
                                    let t = self.struct_term(sn, &fields, &ts);
                                    out.push(Self::val(ty, t));
                                } else if let (
                                    Some(src),
                                    Ty::Bool
                                    | Ty::Uint(_)
                                    | Ty::Bytes(_)
                                    | Ty::Int(_)
                                    | Ty::Addr
                                    | Ty::Contract(_)
                                    | Ty::Enum(..),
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
                            // Decoding reverts on data too short or not of the types' ranges.
                            // Every word is a valid `uint256`, `int256` or `bytes32`, so data of
                            // those alone reverts exactly when it is shorter than their words; of
                            // any other type, the untracked bytes do not tell.
                            let words = out.iter().all(|v| {
                                matches!(v.ty, Ty::Uint(256) | Ty::Int(256) | Ty::Bytes(256))
                            });
                            match &decode_len {
                                Some(len) if words => {
                                    self.reverts_if(&format!("(< {len} {})", 32 * out.len()))
                                }
                                _ => self.reverts_if("true"),
                            }
                            return Ok(out);
                        }
                        let t = self.decl("abi", &Ty::Opaque);
                        return Ok(vec![Self::val(Ty::Opaque, t)]);
                    }
                    let qualified = match self.prog.type_at(callee.span) {
                        Some(_) => self.prog.struct_named(&[], callee),
                        None => {
                            self.contract_named(bn).and_then(|_| self.prog.qualified_struct(bn, m))
                        }
                    };
                    if let Some(k) = qualified
                        && let Some(fields) = self.prog.struct_fields(&k).cloned()
                    {
                        return Ok(vec![self.mk_struct(&k, &fields, args, e.span)?]);
                    }
                    if let Some(uty) =
                        self.prog.udvt_named(base).and_then(|k| self.prog.udvts.get(&k).cloned())
                        && (m == "wrap" || m == "unwrap")
                    {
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
                        // The function the type checker resolves `L.f` to, else the overload
                        // the argument values select.
                        let resolved = self
                            .resolved_lib_fn(callee.span, false)
                            .filter(|(l, _)| std::ptr::eq(*l, lib))
                            .map(|(_, f)| f);
                        let f = resolved
                            .or_else(|| pick(&lib.funcs, m, &vals))
                            .ok_or((e.span, format!("unknown library function `{bn}.{m}`")))?;
                        let argv = self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                        let vals = self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
                        let caps = self.storage_arg_caps(f, &argv, e.span)?;
                        let rets = self.internal_call(lib, f, vals, e.span, true)?;
                        self.write_back_storage_params(f, &argv, &caps, e.span)?;
                        return Ok(rets);
                    }
                    // `A.f(..)` where `A` is in this contract's hierarchy: the `f` that `A` defines
                    // or inherits (the last definition in `A`'s linearization), called internally
                    // and never dispatched to an override.
                    if !self.bound_name(bn)
                        && self.c.lin.iter().any(|x| x == bn)
                        && let Some(base) = self.prog.contract(bn)
                    {
                        let c = self.c;
                        let defs = |n: usize| -> Vec<&'p Func<'a>> {
                            c.funcs
                                .iter()
                                .chain(c.overridden.iter())
                                .filter(|f| f.name == m && f.params.len() == n)
                                .collect()
                        };
                        let owner = base
                            .lin
                            .iter()
                            .rev()
                            .find(|d| defs(argv.len()).iter().any(|f| f.contract == **d));
                        if let Some(owner) = owner {
                            let vals = argv.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                            let cands: Vec<&'p Func<'a>> = defs(vals.len())
                                .into_iter()
                                .filter(|f| f.contract == *owner)
                                .collect();
                            let f = pick_in(cands, &vals)
                                .ok_or((e.span, format!("cannot resolve `{bn}.{m}` here")))?;
                            let argv =
                                self.order_call_args(callee.span, f, args, 0, argv, e.span)?;
                            let vals =
                                self.order_call_args(callee.span, f, args, 0, vals, e.span)?;
                            let caps = self.storage_arg_caps(f, &argv, e.span)?;
                            let rets = self.internal_call(c, f, vals, e.span, false)?;
                            self.write_back_storage_params(f, &argv, &caps, e.span)?;
                            return Ok(rets);
                        }
                    }
                }
                if opts.is_some() && matches!(base.kind, ExprKind::Type(_)) {
                    return Err((e.span, "unsupported call options on this call".to_string()));
                }
                // A bound library function is an internal call, which takes no options: a call
                // with options is external, even when a library function has the same name.
                if opts.is_none()
                    && let Some((lib, f, vals, all)) =
                        self.pick_using(base, m, &argv, callee.span)?
                {
                    let all = self.order_call_args(callee.span, f, args, 1, all, e.span)?;
                    let vals = self.order_call_args(callee.span, f, args, 1, vals, e.span)?;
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
                // The receiver runs first and may itself call (`payable(f()).call{value: 1}`),
                // which resets the pending value: keep this call's, then run its options.
                let bv = self.eval(base)?;
                self.call_value = match opts {
                    Some(opts) => self.eval_call_opts(opts)?,
                    None => value,
                };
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
                        for a in &argv {
                            // `new bytes(n)` only allocates memory, but its length runs for its
                            // effects
                            if let ExprKind::Call(c, inner) = &a.kind
                                && matches!(c.kind, ExprKind::New(_))
                            {
                                for x in inner.exprs() {
                                    self.eval(x)?;
                                }
                                continue;
                            }
                            self.eval(a)?;
                        }
                        // A low-level call may fail (returning false, moving nothing); on success
                        // its value leaves this contract before the callee runs.
                        let ok = self.decl("call_ok", &Ty::Bool);
                        if let Some(v) = value {
                            self.send_value(&v, Some(&ok));
                        }
                        // delegated code runs on our storage, even in a constructor
                        let in_ctor = self.in_ctor;
                        self.in_ctor &= m != "delegatecall";
                        let delegate = std::mem::replace(&mut self.delegate, m == "delegatecall");
                        let r = self.external_call(
                            vec![Ty::Bool, Ty::Opaque],
                            m == "staticcall",
                            e.span,
                        );
                        self.delegate = delegate;
                        self.in_ctor = in_ctor;
                        let mut r = r?;
                        r[0] = Self::val(Ty::Bool, ok.clone());
                        // the frame's latest call: its flag and the return data it gave
                        if self.env.contains_key(RD_N) {
                            let size = self.opaque_len(&r[1].t);
                            let word = self.rd_word(&r[1].t);
                            self.rd_set(Some((ok, size, word)));
                        }
                        Ok(r)
                    }
                    (Ty::Contract(cn), _) => {
                        let value = self.call_value.take();
                        let mut avals = vec![];
                        for a in &argv {
                            avals.push(self.eval(a)?);
                        }
                        let target =
                            self.external_target(cn, m, argv.len(), callee.span, e.span)?;
                        if let Some(f) = target {
                            avals = self.order_call_args(callee.span, f, args, 0, avals, e.span)?;
                        }
                        if self.try_call == Some(e.span) {
                            self.try_checkpoint = Some(TryCheckpoint {
                                guard: self.guard.clone(),
                                env: self.env.clone(),
                                ptrs: self.ptr_state(),
                            });
                        }
                        // An unbounded spec function's applications are mathematical integers,
                        // which no call of code returns, external calls included.
                        if !self.spec && target.is_some_and(|f| f.unbounded) {
                            return Err((
                                e.span,
                                "a @custom:unbounded spec function is for specs only: code may not call it".into(),
                            ));
                        }
                        // `this.f(..)`: this contract's own code answers
                        if let Some(f) =
                            self.self_call_target(base, m, &avals, opts, callee.span, e.span)
                            && let Some(out) =
                                self.self_call(f, &avals, value.as_deref(), e.span)?
                        {
                            return Ok(out);
                        }
                        // `c.f(..)` on an instance this contract pinned at deployment
                        if let Some(out) =
                            self.foreign_call(base, &bv, m, &avals, opts.is_some(), e.span)?
                        {
                            return Ok(out);
                        }
                        let (rets, st) = match target {
                            Some(f) => {
                                (f.rets.iter().map(|(_, t)| t.clone()).collect(), f.is_static())
                            }
                            None => (vec![Ty::Opaque], false),
                        };
                        // the value the callee's specs read as msg.value
                        let sent = value.clone().unwrap_or_else(|| "0".into());
                        // a high-level call with value reverts unless the value is sent
                        if let Some(v) = value {
                            self.send_value(&v, None);
                        }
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
                            self.iface_requires(f, &avals, &sent, e.span)?;
                        }
                        // Any external call may revert (the callee reverts, runs out of gas, or
                        // isn't a contract), unless a try catches it or the interface promises it
                        // returns under its succeeds-if. A succeeds-if that holds only up to a
                        // `@custom:succeeds-to-here` statement says nothing of the rest of the
                        // callee.
                        if self.try_call != Some(e.span) {
                            let live = match target
                                .filter(|f| !f.succeeds.is_empty() && !self.has_mark(f))
                            {
                                // The succeeds-if of a function with code may read what the call
                                // cannot see from here (the callee's state): the call may then
                                // revert, as one without a succeeds-if may.
                                Some(f) => match self.iface_succeeds(f, &avals, &sent) {
                                    Ok(p) => Some(p),
                                    Err(_) if iface.is_none() => None,
                                    Err(err) => return Err(err),
                                },
                                None => None,
                            };
                            match live {
                                Some(p) => self.reverts_if(&format!("(not {p})")),
                                None => self.reverts_if("true"),
                            }
                        } else {
                            // A try catches only the callee's own revert. The code check before
                            // the call and the decoding of what it returns run in the caller,
                            // and revert it, unless the target runs code of the program here
                            // (this contract, or one this VC created).
                            let this = self.env.get("this").map(|v| v.t.clone());
                            let known = this.as_deref() == Some(bv.t.as_str())
                                || self.known_code.iter().any(|(a, _)| *a == bv.t);
                            if !known || target.is_none() {
                                self.reverts_if("true");
                            }
                        }
                        // a contract this VC created whose code here runs nothing outside
                        let quiet = !st && self.quiet_target(&bv.t, m, target);
                        if quiet {
                            // The callee's code runs and may write its own storage, which view
                            // calls read: their answers may change (see `deterministic_view`).
                            self.bump_code_epoch();
                            self.forget_foreign();
                        }
                        let mut out = self.external_call(rets, st || quiet, e.span)?;
                        // A high-level call to an address without code reverts (the callee is
                        // checked for code, or its return data comes back short), and the zero
                        // address holds none: on return the target is not 0.
                        self.assume(&format!("(not (= {} 0))", bv.t));
                        if st && target.is_some() {
                            let tv = Var { ty: bv.ty.clone(), t: bv.t.clone(), len: None };
                            self.deterministic_view(cn, m, target, &tv, &avals, &mut out);
                        }
                        if let Some(f) = iface {
                            self.iface_ensures(f, &avals, &out, &sent, e.span)?;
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
                    if matches!(args.kind, ast::CallArgsKind::Named(_)) {
                        return Err((
                            e.span,
                            "named arguments on a call through a function pointer are not supported"
                                .into(),
                        ));
                    }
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
                // Back to the location the argument named when the call was made.
                match caps.get(i).cloned().flatten() {
                    Some(cap) => self.with_env(cap, |s| s.assign(args[i], v))?,
                    None => self.assign(args[i], v)?,
                }
                continue;
            }
            // a memory object passed by reference: the caller's name for it sees the writes
            match &args[i].peel_parens().kind {
                // storage or calldata passed to a memory parameter is copied into new memory:
                // what the callee writes there never reaches the caller's
                _ if self.copied_into_memory(args[i]) => {}
                // a callee that binds its parameter to another object leaves the caller's with
                // what it wrote before, which its final value does not tell: unknown contents
                ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..)
                    if self.mem_param_rebound(f, &f.params[i].0) =>
                {
                    let ty = f.params[i].1.clone();
                    let t = self.decl("rebound", &ty);
                    self.assign(args[i], Self::val(ty, t))?
                }
                ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..) => {
                    self.assign(args[i], v)?
                }
                // a fresh object: nothing of the caller names it
                ExprKind::New(_) | ExprKind::Array(_) => {}
                _ if self.fresh_memory(args[i]) || self.fresh_call(args[i]) => {}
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
        if self.mem_havoc == Some(self.depth) {
            self.mem_havoc = None;
            self.havoc_mem_locals();
        }
        Ok(())
    }

    /// Whether `f`'s body and modifiers hold no loop and no assembly, so that havocking the
    /// running function's memory references after a call (`havoc_mem_locals`) reaches every
    /// value of them: a loop head keeps what its body's syntactic effects do not name.
    fn mem_havoc_fn_ok(&self, f: &'p Func<'a>) -> bool {
        if self.prog.names.is_none() {
            // by name, a scope's end puts back what a local of the same name hid
            return false;
        }
        let mut bodies: Vec<&'a ast::Block<'a>> = f.item.body.iter().collect();
        for m in f.item.header.modifiers.iter() {
            match self.prog.mod_scope(self.c, f).modifiers.get(m.name.last().as_str()) {
                Some(md) => bodies.extend(md.body.iter()),
                None => return false,
            }
        }
        let mut ok = true;
        for b in bodies {
            for s in b.stmts.iter() {
                walk::all_stmts(s, &mut |s| {
                    ok &= !matches!(
                        s.kind,
                        StmtKind::For { .. }
                            | StmtKind::While(..)
                            | StmtKind::DoWhile(..)
                            | StmtKind::Assembly(_)
                    )
                });
            }
        }
        ok
    }

    /// A call of `f` that writes a memory argument which may share its memory with other
    /// references: rather than refuse it, havoc every memory reference of the running function
    /// once the call returns (`havoc_mem_locals`), which over-approximates whatever the write
    /// reached through them. Only in the verified function itself (an inlined body's caller
    /// holds references of its own), outside a `_` run (which holds the modifier's locals
    /// apart), with no loop or assembly (`mem_havoc_fn_ok`), outside specs, and for a callee
    /// with one memory parameter (it assumes distinct ones name distinct objects) that returns
    /// no memory reference (which would be a new name for the object).
    fn mem_havoc_call(&mut self, f: &'p Func<'a>) -> bool {
        let mem_params = f
            .item
            .header
            .parameters
            .iter()
            .zip(&f.params)
            .filter(|(p, (_, ty))| Self::mem_ref_param(p, ty))
            .count();
        let mem_ret = f
            .item
            .header
            .returns()
            .iter()
            .zip(&f.rets)
            .any(|(p, (_, ty))| Self::mem_ref_param(p, ty));
        let ok = !self.spec
            && self.depth == 0
            && self.mem_under_ph == 0
            && self.mem_havoc_ok
            && mem_params == 1
            && !mem_ret;
        if ok {
            self.mem_havoc = Some(self.depth);
        }
        ok
    }

    /// Every memory reference of the running function (its parameters, returns and locals,
    /// and those a modifier holds apart while its body runs) takes an unknown value.
    fn havoc_mem_locals(&mut self) {
        let is_ref = |v: &Var| matches!(v.ty, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque);
        let local = |s: &Self, k: &str| {
            !(k.contains('.')
                || k == "this"
                || s.is_state(k) && !s.env.contains_key(&Self::st_key(k))
                || s.cd_params.contains(k))
        };
        let keys: Vec<String> = self
            .env
            .iter()
            .filter(|(k, v)| local(self, k) && is_ref(v))
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            let ty = self.env[&k].ty.clone();
            let v = self.fresh_var("mem_havoc", &ty);
            self.env.insert(k, v);
        }
        for i in 0..self.ph.len() {
            for which in 0..2 {
                let env = if which == 0 { &self.ph[i].entry } else { &self.ph[i].cur };
                let keys: Vec<(String, Ty)> = env
                    .iter()
                    .filter(|(_, v)| is_ref(v))
                    .map(|(k, v)| (k.clone(), v.ty.clone()))
                    .collect();
                for (k, ty) in keys {
                    let v = self.fresh_var("mem_havoc", &ty);
                    let env = if which == 0 { &mut self.ph[i].entry } else { &mut self.ph[i].cur };
                    env.insert(k, v);
                }
            }
        }
    }

    /// Whether `e` allocates the memory object it evaluates to, so that no other name refers to
    /// it: `new T(..)`, and the `abi.encode*`, `bytes.concat` and `string.concat` builtins,
    /// which copy their arguments into a new `bytes` or `string`.
    fn fresh_memory(&self, e: &Expr<'_>) -> bool {
        let ExprKind::Call(callee, _) = &e.peel_parens().kind else {
            return false;
        };
        match &callee.peel_parens().kind {
            ExprKind::New(_) => true,
            ExprKind::Member(b, m) => match &b.peel_parens().kind {
                ExprKind::Ident(i) => {
                    i.name == sym::abi
                        && self.prog.global("abi")
                        && matches!(
                            m.as_str(),
                            "encode"
                                | "encodePacked"
                                | "encodeWithSelector"
                                | "encodeWithSignature"
                                | "encodeCall"
                        )
                }
                ExprKind::Type(t) => {
                    m.as_str() == "concat"
                        && matches!(
                            t.kind,
                            ast::TypeKind::Elementary(
                                ast::ElementaryType::Bytes | ast::ElementaryType::String
                            )
                        )
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether `e` names storage or calldata, which passing it to a memory parameter copies: its
    /// roots are state variables (names the verifier always reads as state, see
    /// `split_locals`), storage pointers, or calldata parameters of the function being verified.
    fn copied_into_memory(&self, e: &'a Expr<'a>) -> bool {
        if !matches!(
            e.peel_parens().kind,
            ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..)
        ) {
            return false;
        }
        let roots = walk::root_idents(e);
        !roots.is_empty()
            && roots.iter().all(|i| {
                let r = self.akey(i);
                (self.is_state(&r) && !self.env.contains_key(&Self::st_key(&r)))
                    || self.slocals.contains(&self.key(i))
                    || self.cd_params.contains(&r)
            })
    }

    /// The calldata parameters of function, modifier or constructor `item`, and every name it
    /// declares: parameters, returns, locals and try/catch clause parameters.
    fn frame_of(&self, item: &'a ast::ItemFunction<'a>) -> (FxHashSet<String>, FxHashSet<String>) {
        let name = |v: &ast::VariableDefinition<'_>| v.name.map(|n| n.as_str().to_string());
        let mut cd = FxHashSet::default();
        let mut names = FxHashSet::default();
        for p in item.header.parameters.iter().chain(item.header.returns().iter()) {
            if let Some(n) = name(p) {
                if p.data_location == Some(ast::DataLocation::Calldata) {
                    cd.insert(self.var_key(p));
                }
                names.insert(n);
            }
        }
        let mut body_names = FxHashSet::default();
        for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => body_names.extend(name(v)),
                StmtKind::DeclMulti(vs, _) => body_names
                    .extend(vs.iter().filter_map(|v| v.as_ref().unspan()).filter_map(&name)),
                StmtKind::Try(t) => {
                    for c in t.clauses.iter() {
                        body_names.extend(c.args.iter().filter_map(&name));
                    }
                }
                _ => {}
            });
        }
        // A calldata name declared again in a block is not the parameter while that declaration
        // is in scope: `note_calldata` and `end_scope` track it.
        names.extend(body_names);
        (cd, names)
    }

    /// The function-typed parameters, returns and locals `item` declares, in any block: the only
    /// names a call in its body can reach a function pointer by. Over-approximate, since a
    /// nested declaration may be out of scope at the call.
    fn fn_ptr_names(item: &'a ast::ItemFunction<'a>) -> FxHashSet<String> {
        let ptr = |v: &ast::VariableDefinition<'_>| {
            if matches!(v.ty.kind, ast::TypeKind::Function(_)) {
                v.name.map(|n| n.as_str().to_string())
            } else {
                None
            }
        };
        let mut names: FxHashSet<String> = item
            .header
            .parameters
            .iter()
            .chain(item.header.returns().iter())
            .filter_map(ptr)
            .collect();
        for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => names.extend(ptr(v)),
                StmtKind::DeclMulti(vs, _) => {
                    names.extend(vs.iter().filter_map(|v| v.as_ref().unspan()).filter_map(&ptr))
                }
                StmtKind::Try(t) => {
                    for c in t.clauses.iter() {
                        names.extend(c.args.iter().filter_map(&ptr));
                    }
                }
                _ => {}
            });
        }
        names
    }

    /// Whether `e` is an internal call, by name, whose every candidate callee returns a memory
    /// object it allocated (see `returns_fresh`), so that no name of the caller refers to it.
    fn fresh_call(&self, e: &'a Expr<'a>) -> bool {
        let ExprKind::Call(callee, args) = &e.peel_parens().kind else {
            return false;
        };
        let ExprKind::Ident(id) = &callee.peel_parens().kind else {
            return false;
        };
        // a local or parameter of the running body (a function pointer) shadows the contract's
        // functions of that name
        if self.frame_names.contains(id.as_str()) {
            return false;
        }
        let nargs = args.exprs().count();
        let mut fs = self
            .c
            .funcs
            .iter()
            .filter(|f| {
                f.name == id.as_str() && f.params.len() == nargs && !f.item.kind.is_modifier()
            })
            .peekable();
        fs.peek().is_some() && fs.all(|f| self.returns_fresh(f))
    }

    /// Whether `f` returns one memory object that only it can name: its one return value is a
    /// named variable (which starts as a new object) or `return e` of a fresh object, and the body
    /// only reads and writes the variable's elements and fields, or assigns it a fresh object. Any
    /// other use (passing it to a call, storing it, returning it from a tuple) or any assembly
    /// could leave another name for it. Its elements or fields must be values, since reading one
    /// that is a memory reference (`p.inner = r.inner`) would name part of it elsewhere.
    fn returns_fresh(&self, f: &Func<'_>) -> bool {
        let Some(body) = &f.item.body else {
            return false;
        };
        let rets = f.item.header.returns();
        if rets.len() != 1 || !Self::mem_ref_param(&rets[0], &f.rets[0].1) {
            return false;
        }
        let value = |t: &Ty| !matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque);
        let flat = match &f.rets[0].1 {
            Ty::Arr(e, _) => value(e),
            Ty::Struct(n) => {
                self.prog.struct_fields(n).is_some_and(|fs| fs.iter().all(|(_, t)| value(t)))
            }
            _ => true,
        };
        if !flat {
            return false;
        }
        let name = rets[0].name.map(|n| n.as_str().to_string());
        let is_r = |e: &Expr<'_>| matches!(&e.peel_parens().kind, ExprKind::Ident(i) if Some(i.as_str()) == name.as_deref());
        let (mut ok, mut uses, mut allowed) = (true, 0usize, 0usize);
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    StmtKind::Assembly(_) => ok = false,
                    // a declaration of the return's name shadows it: the name no longer means
                    // the return variable
                    StmtKind::DeclSingle(v)
                        if v.name.is_some_and(|n| Some(n.as_str()) == name.as_deref()) =>
                    {
                        ok = false
                    }
                    StmtKind::DeclMulti(vs, _)
                        if vs.iter().filter_map(|v| v.as_ref().unspan()).any(|v| {
                            v.name.is_some_and(|n| Some(n.as_str()) == name.as_deref())
                        }) =>
                    {
                        ok = false
                    }
                    StmtKind::Try(t)
                        if t.clauses.iter().any(|c| {
                            c.args.iter().any(|v| {
                                v.name.is_some_and(|n| Some(n.as_str()) == name.as_deref())
                            })
                        }) =>
                    {
                        ok = false
                    }
                    StmtKind::Return(Some(e)) if is_r(e) => allowed += 1,
                    StmtKind::Return(Some(e)) => ok &= self.fresh_memory(e),
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Ident(_) if is_r(x) => uses += 1,
                        ExprKind::Index(b, _) | ExprKind::Member(b, _) if is_r(b) => allowed += 1,
                        ExprKind::Assign(l, None, r) if is_r(l) => {
                            ok &= self.fresh_memory(r);
                            allowed += 1;
                        }
                        _ => {}
                    })
                });
            });
        }
        ok && uses == allowed
    }

    /// Memory references are values in this encoding, so two names for one memory object would
    /// drift apart once either is written. Refuse a function that copies a memory reference into
    /// another name (`b = a`, `S memory s = xs[i]`, a call passing it that may return it) and
    /// then writes through either name.
    fn mem_alias_check(&self, f: &'p Func<'a>, rename: &FxHashMap<String, String>) -> R<()> {
        let Some(body) = &f.item.body else {
            return Ok(());
        };
        // memory reference names and their types.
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
                    mem.insert(n.as_str().to_string(), self.ty_of_decl(&v.ty));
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
                    // a value read out of a memory object shares nothing.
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
                // a struct constructor or an array literal holds references to its members'
                // objects.
                ExprKind::Call(callee, args)
                    if matches!(&callee.peel_parens().kind, ExprKind::Ident(i)
                        if vc.prog.struct_fields(i.as_str()).is_some()) =>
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
        // Locals that name another reference again (`memalias::must_alias`) are no new
        // reference; a write through one is a write through what it names, and the reverse.
        let mut class: Vec<(String, String)> = vec![];
        let mut pairs: Vec<(String, String, Span)> = vec![];
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                if let StmtKind::DeclSingle(v) = &s.kind
                    && let Some(n) = v.name
                    && rename.contains_key(&self.var_key(v))
                {
                    let src = v.initializer.as_deref().map(walk::root).unwrap_or_default();
                    class.extend(src.into_iter().map(|r| (n.as_str().to_string(), r)));
                    return;
                }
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
                            // struct and array references stored into containers).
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
        for (a, b, span) in pairs {
            if a == b {
                continue;
            }
            for n in [&a, &b] {
                let written = self.name_written(body, n, span)
                    || class.iter().any(|(x, y)| {
                        (x == n && self.name_written(body, y, span))
                            || (y == n && self.name_written(body, x, span))
                    });
                if written {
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
    /// element rooted at `n` (also `++`, `--` and `delete` of one), assembly that names `n`,
    /// or an internal call whose callee writes the memory parameter `n` is passed as. Rebinding
    /// `n` itself writes no object, and a value read out of `n` (`n.f` of a value type), an
    /// external call (which ABI-copies its arguments) and a builtin write nothing.
    /// The assignment at `except` (the one that made the alias) does not count.
    fn name_written(&self, body: &'a ast::Block<'a>, n: &str, except: Span) -> bool {
        // A local run as another name for `n`'s object (`memalias::must_alias`) writes it too;
        // by name, so a local of another body may count as well.
        let mut ns = vec![n.to_string()];
        for (k, src) in &self.mem_rename {
            if crate::hir::Names::name_of(src) == n {
                ns.push(crate::hir::Names::name_of(k).to_string());
            }
        }
        let is_n = |r: &str| ns.iter().any(|m| m == r);
        let mut hit = false;
        // an access path into `n`, not `n` itself.
        let into = |l: &'a Expr<'a>| {
            !matches!(l.peel_parens().kind, ExprKind::Ident(_))
                && walk::root(l).iter().any(|r| is_n(r))
        };
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                // Assembly that names `n` may write it; one that does not may still write memory
                // through an address it computes, unless it writes only the scratch space and
                // binds no Solidity variable (see `yul::asm_keeps_memory`).
                if let StmtKind::Assembly(a) = &s.kind {
                    hit |= yul::asm_names(&a.block).iter().any(|r| is_n(r))
                        || !yul::asm_keeps_memory(&a.block, n, &|_| Some(true));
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
                            hit |= self.call_mem_writes(x).iter().any(|r| is_n(r));
                        }
                        _ => {}
                    })
                });
            });
        }
        hit
    }

    /// The names of the memory arguments that the call `x` writes: those passed as a memory
    /// parameter its internal callee writes (see `mem_param_written`). An external call
    /// ABI-copies its arguments and a builtin writes none.
    fn call_mem_writes(&self, x: &'a Expr<'a>) -> Vec<String> {
        let saved = std::mem::take(&mut *self.mem_call_writes.borrow_mut());
        let (mut out, mut all) = (BTreeSet::new(), false);
        self.effects(x, &mut out, &mut all, &mut FxHashSet::default());
        let w = std::mem::replace(&mut *self.mem_call_writes.borrow_mut(), saved);
        w.iter().map(|(_, r)| crate::hir::Names::display(Self::unq(r)).to_string()).collect()
    }

    /// Whether some library declares a function named `m`, which a bound call `x.m(..)` may
    /// run instead of the array builtin of that name.
    fn lib_method_named(&self, m: &str) -> bool {
        self.prog
            .contracts
            .iter()
            .any(|c| c.kind == ast::ContractKind::Library && c.funcs.iter().any(|f| f.name == m))
    }

    /// A call that may run user code with a memory argument (not a builtin such as
    /// abi.encode, keccak256 or require).
    fn user_call(&self, callee: &'a Expr<'a>) -> bool {
        match &callee.peel_parens().kind {
            ExprKind::Ident(i) => self.c.funcs.iter().any(|f| f.name == i.as_str()),
            ExprKind::Member(b, m) => {
                let builtin = matches!(&b.peel_parens().kind, ExprKind::Ident(i)
                    if matches!(i.as_str(), "string" | "bytes")
                        || (matches!(i.as_str(), "abi" | "type" | "block" | "msg" | "tx")
                            && self.prog.global(i.as_str())));
                !builtin
                    && (!matches!(m.as_str(), "length" | "push" | "pop" | "concat")
                        || self.lib_method_named(m.as_str()))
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
    /// conservative: a write rooted at `n`, passing it on to a call that may hand the reference
    /// back (see `may_return_ref`), assembly that may write memory other than the scratch space
    /// (see `yul::asm_keeps_memory`), or copying the reference into another variable (which may
    /// then write it) all count.
    ///
    /// A callee's parameter is written when its own body writes it or passes it on to one that
    /// is, so the answer is the least fixed point over the calls reachable from `f`: call cycles
    /// (recursion, or a function pointer, which may hold any function of its arity) are solved
    /// once rather than walked again at every call.
    fn mem_param_written(&self, f: &'p Func<'a>, n: &str) -> bool {
        let key = |f: &Func<'_>, n: &str| (std::ptr::from_ref(f.item).addr(), n.to_string());
        if let Some(&w) = self.mem_written.borrow().get(&key(f, n)) {
            return w;
        }
        // Each question reachable from this one, with whether its body writes the parameter
        // itself and the callee parameters it passes the parameter's object to.
        let mut nodes: FxHashMap<MemKey, (bool, Vec<MemKey>)> = FxHashMap::default();
        let mut work = vec![(f, n.to_string())];
        while let Some((g, m)) = work.pop() {
            let k = key(g, &m);
            if nodes.contains_key(&k) || self.mem_written.borrow().contains_key(&k) {
                continue;
            }
            let (direct, calls) = self.mem_param_writes(g, &m);
            let succ = calls.iter().map(|(h, q)| key(h, q)).collect();
            work.extend(calls);
            nodes.insert(k, (direct, succ));
        }
        let mut written: FxHashMap<(usize, String), bool> =
            nodes.iter().map(|(k, (d, _))| (k.clone(), *d)).collect();
        loop {
            let mut grew = false;
            for (k, (_, succ)) in &nodes {
                if !written[k]
                    && succ.iter().any(|s| {
                        written.get(s).or(self.mem_written.borrow().get(s)).copied() == Some(true)
                    })
                {
                    written.insert(k.clone(), true);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let mut done = self.mem_written.borrow_mut();
        done.extend(written);
        done[&key(f, n)]
    }

    /// Whether `f`'s own body writes its memory parameter `n` (see `mem_param_written`), and
    /// the callee parameters it passes `n`'s object to, which write it if they write theirs.
    fn mem_param_writes(&self, f: &'p Func<'a>, n: &str) -> (bool, Vec<(&'p Func<'a>, String)>) {
        let Some(body) = &f.item.body else {
            // an interface's function runs only as an external call, which copies its arguments.
            let iface = self
                .prog
                .contract(&f.contract)
                .is_some_and(|c| c.kind == ast::ContractKind::Interface);
            return (!iface, vec![]);
        };
        // Modifier arguments run in the function's scope before its body. Each is paired with
        // whether its modifier parameter may receive a memory reference (unknown modifiers may).
        let mut mod_args: Vec<(&'a Expr<'a>, bool)> = vec![];
        for m in f.item.header.modifiers.iter() {
            let params = self
                .prog
                .mod_scope(self.c, f)
                .modifiers
                .get(m.name.last().as_str())
                .map(|md| &md.header.parameters);
            for (i, a) in m.arguments.exprs().enumerate() {
                let by_ref = params.is_none_or(|ps| {
                    ps.get(i).is_none_or(|p| p.data_location == Some(ast::DataLocation::Memory))
                });
                mod_args.push((a, by_ref));
            }
        }
        let outer = self.mem_walk.replace(Some(vec![]));
        self.effect_frames.borrow_mut().push(Self::fn_ptr_names(f.item));
        self.walk_scope.borrow_mut().push(self.prog.mod_scope(self.c, f));
        let direct = self.mem_param_written_body(f, body, &mod_args, n);
        self.walk_scope.borrow_mut().pop();
        self.effect_frames.borrow_mut().pop();
        let calls = std::mem::replace(&mut *self.mem_walk.borrow_mut(), outer).unwrap_or_default();
        let calls = calls
            .into_iter()
            .filter(|(_, _, roots)| {
                roots
                    .iter()
                    .any(|r| r == n || Self::any_named(r, n) || crate::hir::Names::display(r) == n)
            })
            .map(|(g, q, _)| (g, q))
            .collect();
        (direct, calls)
    }

    /// Whether the value of `e` may be a reference to `n`'s object or part of it: through a
    /// branch, an index or member of it, or anything else that mentions `n`, such as a call that
    /// may return its argument. Allocating builtins (`abi.encode` and its kin, `new`)
    /// give a fresh object, and operators compute values, which hold no reference.
    fn may_alias<'x>(&self, e: &'x Expr<'x>, n: &str) -> bool {
        let mentions = |e: &'x Expr<'x>| {
            let mut m = false;
            walk::sub_exprs(e, &mut |x| {
                m |= matches!(&x.kind, ExprKind::Ident(i) if i.as_str() == n)
            });
            m
        };
        // An assignment anywhere in `e` may bind another name to `n`'s object (or part of it)
        // before `e`'s value is taken, as `(b = n[0])[0] == 0 ? b : b` does.
        let mut assigns = false;
        walk::sub_exprs(e, &mut |x| assigns |= matches!(x.kind, ExprKind::Assign(..)));
        if assigns {
            return mentions(e);
        }
        let e = e.peel_parens();
        match &e.kind {
            ExprKind::Ident(i) => i.as_str() == n,
            ExprKind::Ternary(_, a, b) => self.may_alias(a, n) || self.may_alias(b, n),
            ExprKind::Index(b, _) | ExprKind::Member(b, _) => self.may_alias(b, n),
            ExprKind::Tuple(xs) => {
                xs.iter().filter_map(|x| x.as_ref().unspan()).any(|x| self.may_alias(x, n))
            }
            ExprKind::Binary(..) | ExprKind::Unary(..) | ExprKind::Lit(..) => false,
            ExprKind::Call(callee, _)
                if match &callee.peel_parens().kind {
                    ExprKind::New(_) => true,
                    ExprKind::Member(b, m) => {
                        matches!(&b.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == "abi" && self.prog.global("abi"))
                            && m.as_str().starts_with("encode")
                    }
                    _ => false,
                } =>
            {
                false
            }
            _ => mentions(e),
        }
    }

    /// Whether a call through `callee` with `nargs` arguments may return a memory reference one
    /// of its arguments shares, or run an internal function whose writes `effects` does not
    /// follow: an internal or library function (or one a pointer may hold) that returns a
    /// reference type, a struct constructor, or a call through a function-typed struct field.
    /// An external call, a creation, a type conversion and a builtin return none.
    fn may_return_ref(&self, callee: &'a Expr<'a>, nargs: usize) -> bool {
        let refty = |f: &Func<'_>| {
            f.rets.iter().any(|(_, t)| matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque))
        };
        match &callee.peel_parens().kind {
            ExprKind::Ident(i) => {
                let n = i.as_str();
                if self.prog.struct_fields(n).is_some() || self.var_named(n) {
                    return true;
                }
                let free = self.prog.contract(FREE).map(|l| &l.funcs[..]).unwrap_or(&[]);
                let scope = self.walk_scope.borrow().last().copied().unwrap_or(self.c);
                let named: Vec<&Func<'a>> = scope
                    .funcs
                    .iter()
                    .chain(free)
                    .filter(|f| f.name == n && f.params.len() == nargs)
                    .collect();
                if named.is_empty() {
                    // a builtin or conversion returns no reference; else a pointer.
                    return !self.names_no_pointer(n);
                }
                named.into_iter().any(refty)
            }
            ExprKind::Member(base, m) => {
                let m = m.as_str();
                if let ExprKind::Ident(b) = &base.peel_parens().kind {
                    let b = b.as_str();
                    if b == "abi"
                        && self.prog.global(b)
                        && !self.bound_name(b)
                        && self.prog.contract(b).is_none()
                    {
                        return false;
                    }
                    // `super.f` or `A.f` of the hierarchy: any definition of that name.
                    if b == "super" || self.c.lin.iter().any(|x| x == b) {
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
                if self.prog.using_fns(m, nargs).into_iter().any(|(_, f)| refty(f)) {
                    return true;
                }
                // an internal function pointer held in a struct field; else `T(addr).f(..)`,
                // `addr.call(..)` and the like: external, ABI-copied.
                self.prog.structs.iter().any(|(_, fs)| {
                    fs.iter().any(|(n, t)| n == m && matches!(t, Ty::Fn(_) | Ty::Opaque))
                })
            }
            // call options apply only to external calls and creations.
            ExprKind::New(_) | ExprKind::Type(_) | ExprKind::CallOptions(..) => false,
            _ => true,
        }
    }

    fn mem_param_written_body(
        &self,
        f: &'p Func<'a>,
        body: &'a ast::Block<'a>,
        mod_args: &[(&'a Expr<'a>, bool)],
        n: &str,
    ) -> bool {
        let is_n =
            |e: &Expr<'_>| matches!(&e.peel_parens().kind, ExprKind::Ident(i) if i.as_str() == n);
        let mut hit = false;
        let mut out = BTreeSet::new();
        let mut all = false;
        let mut expr = |x: &'a Expr<'a>| {
            self.effects(x, &mut out, &mut all, &mut FxHashSet::default());
            match &x.kind {
                ExprKind::Call(callee, args) => {
                    // What a callee writes through the parameter `n` is passed as is the
                    // call edge `effects` records. Passing `n` on writes it here only when
                    // the call may hand the reference back (see `may_return_ref`); an
                    // external call copies its arguments.
                    let mut passed =
                        args.exprs().any(is_n) && !self.reads_mem_args(f, callee, args.len());
                    if let ExprKind::Member(b, _) = &callee.peel_parens().kind
                        && is_n(b)
                    {
                        passed = true;
                    }
                    if passed && self.may_return_ref(callee, args.len()) {
                        hit = true;
                    }
                }
                ExprKind::Assign(_, _, r) if is_n(r) => hit = true,
                ExprKind::Ternary(_, a, b) if is_n(a) || is_n(b) => hit = true,
                _ => {}
            }
        };
        // Each name `f` declares, with whether a declaration of it is in memory: what an
        // assignment in its assembly may point into `n`'s object (see `yul::asm_keeps_memory`).
        let mut sol_vars: FxHashMap<String, bool> = FxHashMap::default();
        let mut note = |v: &ast::VariableDefinition<'_>| {
            if let Some(i) = v.name {
                *sol_vars.entry(i.as_str().to_string()).or_default() |=
                    v.data_location == Some(ast::DataLocation::Memory);
            }
        };
        for v in f.item.header.parameters.iter().chain(f.item.header.returns()) {
            note(v);
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => note(v),
                StmtKind::DeclMulti(vs, _) => {
                    vs.iter().filter_map(|v| v.as_ref().unspan()).for_each(&mut note)
                }
                StmtKind::Try(t) => {
                    t.clauses.iter().flat_map(|c| c.args.iter()).for_each(&mut note)
                }
                _ => {}
            });
        }
        let sol_var = |s: &str| sol_vars.get(s).copied();
        // A modifier argument may write `n` itself, or hand `n` to the modifier, whose body may
        // then write it through its own parameter.
        let mut passed = false;
        for &(a, by_ref) in mod_args {
            // A reference the modifier receives may be `n`'s object or part of it (see
            // `may_alias`); a value parameter copies it.
            passed |= by_ref && self.may_alias(a, n);
            walk::sub_exprs(a, &mut expr);
        }
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| {
                match &s.kind {
                    // Assembly may write any memory, or make a Solidity reference point into
                    // `n`'s object, unless it only writes the scratch space.
                    StmtKind::Assembly(a) if !yul::asm_keeps_memory(&a.block, n, &sol_var) => {
                        passed = true
                    }
                    StmtKind::DeclSingle(v) if v.initializer.as_deref().is_some_and(is_n) => {
                        passed = true
                    }
                    StmtKind::DeclMulti(_, e) if walk::root(e).iter().any(|r| r == n) => {
                        passed = true
                    }
                    // returning a reference into it makes the caller's result an alias; a
                    // function returning only value types returns copies.
                    StmtKind::Return(Some(e))
                        if walk::root(e).iter().any(|r| r == n)
                            && f.rets.iter().any(|(_, t)| {
                                matches!(t, Ty::Arr(..) | Ty::Struct(_) | Ty::Opaque)
                            }) =>
                    {
                        passed = true
                    }
                    _ => {}
                }
                walk::stmt_exprs(s, &mut |e| walk::sub_exprs(e, &mut expr));
            });
        }
        drop(expr);
        // `effects` keys a local by its declaration: any of `n`'s name may be it.
        hit || passed || out.iter().any(|k| crate::hir::Names::display(Self::unq(k)) == n)
    }

    /// Whether the call `callee(..)` in `f`'s body only reads its memory arguments: an
    /// `abi.*` builtin, or a low-level `call`, `staticcall` or `delegatecall` on an address
    /// variable, which copy them out (the callee runs in its own memory). Any other call may be
    /// an internal function that writes them.
    fn reads_mem_args(&self, f: &Func<'a>, callee: &Expr<'_>, nargs: usize) -> bool {
        let ExprKind::Member(b, m) = &callee.peel_parens().kind else { return false };
        let ExprKind::Ident(b) = &b.peel_parens().kind else { return false };
        let (b, m) = (b.as_str(), m.as_str());
        // The names `f` declares for `b`, with whether each is an address.
        let mut decls = vec![];
        let mut note = |v: &ast::VariableDefinition<'_>| {
            if v.name.is_some_and(|i| i.as_str() == b) {
                decls.push(matches!(
                    v.ty.kind,
                    ast::TypeKind::Elementary(ast::ElementaryType::Address(_))
                ));
            }
        };
        for v in f.item.header.parameters.iter().chain(f.item.header.returns()) {
            note(v);
        }
        for s in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => note(v),
                StmtKind::DeclMulti(vs, _) => {
                    vs.iter().filter_map(|v| v.as_ref().unspan()).for_each(&mut note)
                }
                StmtKind::Try(t) => {
                    t.clauses.iter().flat_map(|c| c.args.iter()).for_each(&mut note)
                }
                _ => {}
            });
        }
        if b == "abi" {
            return self.prog.global(b)
                && decls.is_empty()
                && self.prog.contract(b).is_none()
                && !self
                    .prog
                    .contracts
                    .iter()
                    .any(|c| c.state.iter().any(|s| crate::hir::Names::display(&s.name) == b));
        }
        if !matches!(m, "call" | "staticcall" | "delegatecall") || decls.is_empty() {
            return false;
        }
        // A library function a `using` directive attaches under that name may be what runs.
        let attached = self.prog.using_fns(m, nargs).iter().any(|(c, g)| {
            self.prog
                .using
                .values()
                .any(|att| att.contains(&c.name) || att.contains(&format!("{}.{}", c.name, g.name)))
        });
        !attached && decls.iter().all(|&a| a)
    }

    fn cast(&mut self, ty: Ty, v: Val) -> Val {
        if v.ty == Ty::Lit && !self.spec {
            return Self::val(ty, v.t);
        }
        if let (Ty::Bytes(n), Ty::Opaque) = (&ty, &v.ty) {
            let n = *n as usize;
            if let Some(t) = Self::str_bytes(n, &v.t) {
                return Self::val(ty, t);
            }
            // Unset bytes are empty: every byte of the result is padding.
            if v.t == "0" {
                return Self::val(ty, "0");
            }
            // Other bytes are unknown here, but each width reads them through its own function,
            // so no relabeled term makes two widths of one value equal.
            let f = format!("sv_bytes{n}");
            self.declare_fun(&f, 1, "Int");
            let t = format!("({f} {})", v.t);
            if self.bound.is_empty() {
                self.smt.send(&format!("(assert {})\n", ty.range(&t).unwrap()));
            }
            return Self::val(ty, t);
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
        let q = self
            .prog
            .quants
            .get(idx)
            .cloned()
            .ok_or((body.span, "a quantifier the spec parser did not write".to_string()))?;
        let mut saved = vec![];
        let mut decls = vec![];
        let mut ranges = vec![];
        for (tytxt, name) in &q.binders {
            let ty = parse_ty_text(tytxt)
                .ok_or((body.span, format!("unknown binder type `{tytxt}`")))?;
            // A real binder is a real, and only where the code declares nothing named `real`.
            if ty.has_real() && (ty != Ty::Real || self.prog.declares("real")) {
                return Err((body.span, format!("binder type `{tytxt}` is not supported here")));
            }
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
        self.quant_facts.push(vec![]);
        let b = self.eval_spec(body);
        // Facts that hold of the hashes the body built from its binders (injectivity, word
        // projections): valid wherever the solver's hash model is, so they may guard the body.
        ranges.extend(self.quant_facts.pop().unwrap_or_default());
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
        let (g, gspan) = c.lock.as_ref()?;
        if let Some(sp) = &c.lock_expr {
            return Some(self.eval_spec(sp.expr).map(|v| v.t));
        }
        self.env.get(&self.guard_key(g, *gspan)).map(|v| Ok(v.t.clone()))
    }

    /// The key of the plain guard variable `g` of `@custom:reentrancy-guard` (its tag at
    /// `gspan`): of several state variables of its name (`Contract::shared`), the one the name
    /// means on the contract whose doc comment holds the tag; else its name.
    fn guard_key(&self, g: &str, gspan: Span) -> String {
        if let Some(names) = &self.prog.names
            && self.c.shared.iter().any(|s| s == g)
            && let Some(cn) = self.prog.doc_scopes.get(&gspan)
            && let Some(crate::hir::Meaning::Var(d)) = names.in_scope(Some(cn), gspan, g)
            && let Some(sv) = self
                .c
                .state
                .iter()
                .find(|s| s.ghost_decl.is_none() && !s.span.is_dummy() && s.span.contains(*d))
        {
            return sv.name.clone();
        }
        g.to_string()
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
                    && let n = self.sname(i)
                    && self.c.state.iter().any(|s| s.name == n && !s.ghost)
                {
                    out.insert(n);
                }
            });
        }
        out
    }

    /// Whether these statements mention one of `names`, directly or through modifiers and the
    /// internal functions (and `super` targets) they call.
    fn reaches_names(
        &self,
        stmts: Vec<&'a Stmt<'a>>,
        names: &FxHashSet<String>,
        seen: &mut FxHashSet<String>,
    ) -> bool {
        let mut hit = false;
        // Each call by its name and its number of arguments: an overload of another arity is
        // another function (Solidity has no default arguments).
        let mut calls: Vec<(String, usize)> = vec![];
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        // By spelling: a state variable's key reaches every use of its name.
                        ExprKind::Ident(i)
                            if names.contains(i.as_str())
                                || names
                                    .iter()
                                    .any(|n| crate::hir::Names::display(n) == i.as_str()) =>
                        {
                            hit = true
                        }
                        ExprKind::Call(c, args) => match &c.peel_parens().kind {
                            ExprKind::Ident(i) => calls.push((i.as_str().to_string(), args.len())),
                            // `super.f(..)`, and `A.f(..)` for a contract `A` of the hierarchy
                            ExprKind::Member(b, m)
                                if matches!(&b.kind, ExprKind::Ident(i)
                                    if i.name == sym::super_
                                        || !self.bound_name(i.as_str())
                                            && self.c.lin.iter().any(|x| x == i.as_str())) =>
                            {
                                calls.push((m.as_str().to_string(), args.len()))
                            }
                            _ => {}
                        },
                        _ => {}
                    })
                });
            });
        }
        if hit {
            return true;
        }
        let c = self.c;
        for (n, nargs) in calls {
            for g in c
                .funcs
                .iter()
                .chain(c.overridden.iter())
                .filter(|g| g.name == n && g.params.len() == nargs)
            {
                let key = format!(
                    "{}.{}/{}@{:x}",
                    g.contract,
                    g.name,
                    g.params.len(),
                    std::ptr::from_ref(g.item).addr()
                );
                if !seen.insert(key) {
                    continue;
                }
                if self.reaches_names(self.fn_stmts(g), names, seen) {
                    return true;
                }
            }
        }
        false
    }

    /// A function's body statements followed by its modifiers' bodies.
    fn fn_stmts(&self, f: &'p Func<'a>) -> Vec<&'a Stmt<'a>> {
        let mut stmts: Vec<&'a Stmt<'a>> = vec![];
        if let Some(b) = &f.item.body {
            stmts.extend(b.stmts.iter());
        }
        for m in f.item.header.modifiers.iter() {
            if let Some(md) = self.prog.mod_scope(self.c, f).modifiers.get(m.name.last().as_str())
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
        self.fails.clear();
        self.checks = 1;
        self.broadcast_on.clear();
        self.mem_escape_err = None;
        // no grounded queries here: quantified facts are assumed as they are.
        self.smt.qon = false;
        self.qfacts.clear();
        let r = (|| -> R<()> {
            let lemmas = broadcast::active(self.prog, self.c, f)?;
            self.broadcast(lemmas, true)?;
            self.init_env(false)?;
            for (n, ty) in &self.keyed_params(f) {
                let v = self.fresh_var(n, ty);
                self.env.insert(n.clone(), v);
            }
            for (n, ty) in &self.keyed_rets(f) {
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
                    let v = self.eval_state_spec(inv.expr)?;
                    self.assume(&v.t);
                }
                for p in &c.lock_stable {
                    pre.push(self.eval_spec(p.expr)?.t);
                }
            }
            self.old = Some(self.env.clone());
            self.frames.push(Frame { rets: self.keyed_rets(f), exits: vec![] });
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
        let r = r.and(self.mem_escape_exit(f));
        let r = r.and(self.solver_error(f.item.header.span));
        self.smt.send(
            "(pop 1)
",
        );
        self.smt.clear_error();
        FnReport {
            name: format!("{}.{} [reentrancy guard]", self.c.name, f.name),
            checks: self.checks,
            fails: std::mem::take(&mut self.fails),
            unsupported: r.err(),
            warnings: vec![],
            inferred: vec![],
            loop_heads: vec![],
        }
    }

    /// Debit `v` wei from this contract (EVM CALL moves value before the callee runs). With
    /// `ok`, only when the call succeeds, and success implies the balance covered it.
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
    fn transfer_send(&mut self, m: &str, to: &str, v: Val) -> R<Vec<Val>> {
        // a call to the recipient: it may return data
        self.rd_note(None);
        // The recipient runs with a 2300 gas stipend: too little to write storage (SSTORE
        // needs more than 2300 gas left) but enough to reenter us and write transient storage.
        self.with_storage(|s| {
            let c = s.c;
            for sv in c.state.iter().filter(|sv| sv.transient && !sv.constant) {
                let fv = s.fresh_var(&sv.name, &sv.ty);
                s.env.insert(sv.name.clone(), fv);
            }
            s.havoc_lib_transient();
            Ok(())
        })?;
        let (Some(bal), Some(this)) =
            (self.env.get("__balance").cloned(), self.env.get("this").cloned())
        else {
            if m == "send" {
                let t = self.decl("send", &Ty::Bool);
                return Ok(vec![Self::val(Ty::Bool, t)]);
            }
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
            Ok(vec![])
        } else {
            let ok = self.decl("send", &Ty::Bool);
            self.assume(&format!("(=> {ok} {enough})"));
            self.bind(
                "__balance",
                bal.ty.clone(),
                Self::val(bal.ty.clone(), format!("(ite {ok} {moved} {})", bal.t)),
            );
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
                self.env.insert(hk, v);
            } else if k.contains('.') && self.env.contains_key(&k) {
                self.env.insert(k, v);
            }
        }
        self.aliases = saved_aliases;
        self.slocals = saved_slocals;
        self.alias_env = saved_alias_env;
        self.c = saved_c;
        r
    }

    /// Code at some address may have changed (see `__code_epoch`).
    fn bump_code_epoch(&mut self) {
        // Library code inlined into the verified contract holds the epoch as the host's.
        if self.in_library() {
            return self.with_host(|s| s.bump_code_epoch());
        }
        if let Some(ep) = self.env.get("__code_epoch").cloned() {
            let ne = self.fresh_var("__code_epoch", &ep.ty);
            self.bind("__code_epoch", ep.ty.clone(), ne);
        }
    }

    /// Runs every call option, in order, for its effects (`gas: g()` may write state), and
    /// returns the `value` one, the only option that moves ETH.
    fn eval_call_opts(&mut self, opts: &'a ast::NamedArgList<'a>) -> R<Option<String>> {
        let mut value = None;
        for o in opts.iter() {
            let v = self.eval(o.value)?;
            if o.name.name == sym::value {
                value = Some(v.t);
            }
        }
        Ok(value)
    }

    /// Starts the record of the frame's latest external call (`RD_N`): no call yet.
    fn rd_start(&mut self) {
        let u = Ty::Uint(256);
        self.env.insert(RD_N.into(), Var { ty: u.clone(), t: "0".into(), len: None });
        self.env.insert(RD_OK.into(), Var { ty: Ty::Bool, t: "false".into(), len: None });
        self.env.insert(RD_SIZE.into(), Var { ty: u.clone(), t: "0".into(), len: None });
        self.env.insert(RD_WORD.into(), Var { ty: u, t: "0".into(), len: None });
    }

    /// Notes a call this frame makes (an external or low-level call, a creation, a transfer, a
    /// precompile, a delegatecall into a library), while the record is kept: one more call on
    /// this path, and its result `rec` (success, return data length, first word), unknown when
    /// `None`.
    fn rd_note(&mut self, rec: Option<(String, String, String)>) {
        if self.spec {
            return;
        }
        let Some(n) = self.env.get(RD_N).map(|v| v.t.clone()) else { return };
        let n = if n == "0" { "1" } else { "2" };
        self.env.insert(RD_N.into(), Var { ty: Ty::Uint(256), t: n.into(), len: None });
        self.rd_set(rec);
    }

    /// Sets what the frame's latest call returned (see `rd_note`), without counting a call.
    fn rd_set(&mut self, rec: Option<(String, String, String)>) {
        if self.spec || !self.env.contains_key(RD_N) {
            return;
        }
        let (ok, size, word) = match rec {
            Some(r) => r,
            None => {
                let ok = self.decl("call_ok", &Ty::Bool);
                let rd = self.decl("returndata", &Ty::Opaque);
                let size = self.opaque_len(&rd);
                let word = self.rd_word(&rd);
                (ok, size, word)
            }
        };
        let u = Ty::Uint(256);
        self.env.insert(RD_OK.into(), Var { ty: Ty::Bool, t: ok, len: None });
        self.env.insert(RD_SIZE.into(), Var { ty: u.clone(), t: size, len: None });
        self.env.insert(RD_WORD.into(), Var { ty: u, t: word, len: None });
    }

    /// The first 32 bytes of bytes value `rd` as a big-endian word, with zero bytes past its
    /// length.
    fn rd_word(&mut self, rd: &str) -> String {
        let byte = self.bytes_byte_fn();
        let len = self.opaque_len(rd);
        let mut parts = vec![];
        for i in 0..32u32 {
            let b = format!("({byte} {rd} {i})");
            self.smt.send(&format!("(assert {})\n", Ty::Uint(8).range(&b).unwrap()));
            parts.push(format!("(* {} (ite (< {i} {len}) {b} 0))", num(&pow2(8 * (31 - i)))));
        }
        let w = self.def("rdword", "Int", &format!("(+ {})", parts.join(" ")));
        self.ranges.insert(w.clone(), (BigInt::from(0), pow2(256) - 1));
        w
    }

    /// A return data builtin (`RD_BUILTINS`) in a spec.
    fn rd_read(&mut self, n: &str, span: Span) -> R<Val> {
        let key = match n {
            "__call_success" => RD_OK,
            "__returndatasize" => RD_SIZE,
            _ => RD_WORD,
        };
        match self.rd_spec {
            RdSpec::Off => {
                return Err((
                    span,
                    format!(
                        "`{n}` (the latest external call's result) is only allowed in a function's postconditions"
                    ),
                ));
            }
            RdSpec::Own => match self.env.get(RD_N).map(|v| v.t.as_str()) {
                Some("1") => {}
                Some("0") => {
                    return Err((
                        span,
                        format!("`{n}` reads the latest external call, but the body makes none"),
                    ));
                }
                _ => {
                    return Err((
                        span,
                        format!(
                            "`{n}` needs exactly one external call on every path through the body, but some path makes more than one or none, or calls in a loop"
                        ),
                    ));
                }
            },
            RdSpec::Summary => {}
        }
        self.env.get(key).cloned().ok_or((span, format!("`{n}` is not available here")))
    }

    fn external_call(&mut self, rets: Vec<Ty>, is_static: bool, span: Span) -> R<Vec<Val>> {
        // Outside code reads and writes the state, not the running body's locals of its names.
        self.with_storage(|s| s.external_call_inner(rets, is_static, span))
    }

    fn external_call_inner(&mut self, rets: Vec<Ty>, is_static: bool, span: Span) -> R<Vec<Val>> {
        if self.in_library() {
            return self.with_host(|s| s.external_call(rets, is_static, span));
        }
        // a call this frame makes: what it returns is unknown unless the caller says (`rd_set`)
        self.rd_note(None);
        if !self.spec && !is_static {
            self.havoc_lib_transient();
        }
        self.call_value = None;
        if !is_static {
            self.bump_code_epoch();
            // outside code may run: it may change what code the created addresses hold
            self.known_code.clear();
            self.forget_foreign();
        }
        // In a constructor this contract's address holds no code yet, so the callee cannot run any
        // of it: the call acts as one under a reentrancy lock that leaves no entry point open.
        // Only a delegatecall runs outside code on our storage, and it clears `in_ctor`.
        let ctor = self.in_ctor && !self.spec && !is_static;
        // Delegated code runs on our storage whatever lock we hold: it may write anything,
        // the lock included, and spend our ETH.
        let locked = ctor || !self.spec && !is_static && !self.delegate && self.lock_held();
        // Entry points the callee can still reach under the lock: the invariants must hold before
        // the call, and afterwards everything those entry points may write is unknown (each of
        // them preserves the invariants, which are proved separately).
        let open: Vec<&'p Func<'a>> = if locked && !ctor {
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
                items.push((self.eval_state_spec(inv.expr)?.t, inv));
            }
            self.check_invs(items, "contract invariant must hold before an external call (entry points without the reentrancy lock can still run)", span);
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
                    let v = self.eval_state_spec(inv.expr)?;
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
                items.push((self.eval_state_spec(inv.expr)?.t, inv));
            }
            self.check_invs(
                items,
                "contract invariant must hold before an external call (reentrancy)",
                span,
            );
            let pre_call = self.env.clone();
            // reentrant calls run in this transaction, at this block.timestamp: __time is
            // unchanged; they run in frames of their own, so this frame's ghosts are unchanged too.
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
                let v = self.eval_state_spec(inv.expr)?;
                self.assume(&v.t);
            }
            self.assume_call_stable(pre_call)?;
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
        // A delegatecall runs code of any kind in this contract's storage, not whole runs of its
        // entry points, so it keeps no relation.
        if c.call_stable.is_empty() || self.delegate {
            return Ok(());
        }
        let saved = self.old.replace(pre);
        let r = (|| -> R<()> {
            for rel in &c.call_stable {
                let v = self.eval_call_stable(rel.expr)?;
                self.assume(&v.t);
            }
            Ok(())
        })();
        self.old = saved;
        r
    }

    /// A `@custom:call-stable` relation, now and in `old`, over this contract's own state alone:
    /// nothing else is in scope while it is evaluated (no balance, code, environment, local or
    /// storage pointer), so a relation that reads anything else, through a helper too, is
    /// refused rather than taken as kept across calls that may change it.
    fn eval_call_stable(&mut self, e: &'a Expr<'a>) -> R<Val> {
        let c = self.c;
        let own = |env: &Env| -> Env {
            Self::storage_view(env)
                .into_iter()
                // the contract's own state, not the synthetic world the verifier keeps beside it
                // (`__balance` of every account, the code epoch), which other accounts move
                .filter(|(k, _)| !k.starts_with("__") && c.state.iter().any(|s| &s.name == k))
                .collect()
        };
        let now = own(&self.env);
        let old = self.old.as_ref().map(own);
        let saved_env = std::mem::replace(&mut self.env, now);
        let saved_old = std::mem::replace(&mut self.old, old);
        let saved_ptrs = self.ptr_state();
        self.set_ptr_state(Default::default());
        let r = self.eval_spec(e);
        self.env = saved_env;
        self.old = saved_old;
        self.set_ptr_state(saved_ptrs);
        r
    }

    /// The `@custom:call-stable` relations are preorders: reflexive and transitive over any
    /// states of the contract (checked from the exit of every entry point).
    fn check_call_stable_preorder(&mut self, span: Span) -> R<()> {
        let c = self.c;
        let saved_env = self.env.clone();
        let view = Self::storage_view(&saved_env);
        let saved_old = self.old.take();
        let saved_guard = std::mem::replace(&mut self.guard, "true".into());
        let r = (|| -> R<()> {
            let mut states = vec![];
            for _ in 0..3 {
                let mut e = view.clone();
                for sv in c.state.iter().filter(|s| !s.constant && !s.immutable) {
                    let v = self.fresh_var(&sv.name, &sv.ty);
                    e.insert(sv.name.clone(), v);
                }
                states.push(e);
            }
            let at = |s: &mut Self, from: usize, to: usize, rel: &'p Spec<'a>| -> R<String> {
                s.old = Some(states[from].clone());
                s.env = states[to].clone();
                Ok(s.eval_call_stable(rel.expr)?.t)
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
        func: Option<&'p Func<'a>>,
        target: &Var,
        args: &[Val],
        out: &mut [Val],
    ) {
        let scalar = |ty: &Ty| {
            matches!(
                ty,
                Ty::Uint(_) | Ty::Bytes(_) | Ty::Int(_) | Ty::Bool | Ty::Addr | Ty::Contract(_)
            )
        };
        if !self.bound.is_empty()
            || !scalar(&target.ty)
            || !args.iter().all(|a| scalar(&a.ty))
            || !out.iter().all(|o| scalar(&o.ty))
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
        // Overloads of one name and arity are different functions, whose arguments may erase
        // to the same terms (`f(uint256)` and `f(address)`): with the compiler's names, each
        // overload's results are a function of their own, named by its parameter types.
        let overload = self.prog.names.as_ref().and_then(|names| {
            let f = func?;
            let c = self.prog.contract(cn)?;
            let n = c.funcs.iter().filter(|g| g.name == m && g.params.len() == args.len()).count();
            if n > 1 { names.sig(f.span) } else { None }
        });
        for (i, o) in out.iter_mut().enumerate() {
            let f = match overload {
                Some(sig) => format!("|sv_view {cn}.{m}({sig}) {i}|"),
                None => format!("|sv_view {cn}.{m}/{} {i}|", args.len()),
            };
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
        // A name several declarations share names no one type.
        self.nominal_by_name(e)
            .filter(|n| !self.prog.types.as_ref().is_some_and(|tk| tk.shared.contains(n)))
    }

    fn nominal_by_name(&self, e: &'a Expr<'a>) -> Option<String> {
        if let ExprKind::Ident(n) = &e.peel_parens().kind {
            return self.var_type_name(n.as_str());
        }
        let ExprKind::Call(callee, args) = &e.peel_parens().kind else {
            return None;
        };
        match &callee.peel_parens().kind {
            ExprKind::Member(b, m) => {
                let m = m.as_str();
                if let ExprKind::Ident(bn) = &b.peel_parens().kind
                    && m == "wrap"
                    && self.prog.udvts.contains_key(bn.as_str())
                {
                    return Some(bn.as_str().to_string());
                }
                let n = args.exprs().count();
                let cands = self.prog.attached_fns(&self.c.name, m, n);
                let want = self.nominal(b);
                let f = cands
                    .iter()
                    .find(|(_, f)| {
                        want.is_some()
                            && f.item.header.parameters.first().and_then(|p| decl_type_name(&p.ty))
                                == want
                    })
                    .or(if cands.len() == 1 { cands.first() } else { None })?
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

    /// The declared type name of variable `n` of the function being verified, while its own
    /// body (not a callee's or a modifier's) runs and every declaration of `n` in it agrees.
    fn var_type_name(&self, n: &str) -> Option<String> {
        let f = self.cur_func?;
        if self.depth != 0 || self.cur.last().is_none_or(|c| c.is_empty()) {
            return None;
        }
        let mut names: FxHashSet<Option<String>> = FxHashSet::default();
        let mut note = |v: &'a ast::VariableDefinition<'a>| {
            if v.name.is_some_and(|m| m.as_str() == n) {
                names.insert(decl_type_name(&v.ty));
            }
        };
        for p in f.item.header.parameters.iter().chain(f.item.header.returns().iter()) {
            note(p);
        }
        for s in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => note(v),
                StmtKind::DeclMulti(vs, _) => {
                    for v in vs.iter().filter_map(|v| v.as_ref().unspan()) {
                        note(v);
                    }
                }
                _ => {}
            });
        }
        if names.len() == 1 { names.into_iter().next().unwrap() } else { None }
    }

    /// Resolve `base.m(argv)`, whose callee is at `callee`, to a library or free function a
    /// `using` directive attaches: the one the type checker resolves it to, when the compiler
    /// has that answer; else by the receiver's declared named type when it is known, otherwise
    /// by argument types.
    #[allow(clippy::type_complexity)]
    fn pick_using(
        &mut self,
        base: &'a Expr<'a>,
        m: &str,
        argv: &[&'a Expr<'a>],
        callee: Span,
    ) -> R<Option<(&'p Contract<'a>, &'p Func<'a>, Vec<Val>, Vec<&'a Expr<'a>>)>> {
        let mut all: Vec<&'a Expr<'a>> = vec![base];
        all.extend(argv.iter().copied());
        if let Some(names) = &self.prog.names
            && let Some(r) = names.callee(callee)
        {
            // The compiler resolved the call to a function: one `using for` attaches runs
            // exactly that function, and any other function is no bound call.
            if !r.attached {
                return Ok(None);
            }
            if let Some((lib, f)) = self.resolved_lib_fn(callee, true) {
                let vals = all.iter().map(|a| self.eval(a)).collect::<R<Vec<_>>>()?;
                return Ok(Some((lib, f, vals, all)));
            }
        }
        // Only what a `using` directive in force here attaches: without one `arr.pop()` is
        // the builtin, whatever library function shares its name.
        let cands = self.prog.attached_fns(&self.c.name, m, argv.len());
        if cands.is_empty() {
            return Ok(None);
        }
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
                    // Overloads whose receivers erase to the receiver's type (user-defined value
                    // types over one underlying type) are told apart by its declared type alone.
                    let tied: FxHashSet<Option<String>> = cands
                        .iter()
                        .filter(|(_, f)| f.params.first().is_some_and(|p| p.1 == vals[0].ty))
                        .map(|(_, f)| {
                            f.item.header.parameters.first().and_then(|p| decl_type_name(&p.ty))
                        })
                        .collect();
                    if tied.len() > 1 {
                        return Err((
                            base.span,
                            format!(
                                "cannot tell which overload of `{m}` the receiver's declared type selects"
                            ),
                        ));
                    }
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
        // A public or external library function runs by delegatecall, which replaces the
        // frame's latest return data.
        if library
            && !self.spec
            && matches!(
                f.item.header.visibility(),
                Some(ast::Visibility::Public | ast::Visibility::External)
            )
        {
            self.rd_note(None);
        }
        // The callee's specs read none of the caller's return data.
        let saved = std::mem::replace(&mut self.rd_spec, RdSpec::Off);
        let r = self.internal_call_inner(c, f, args, span, library);
        self.rd_spec = saved;
        r
    }

    fn internal_call_inner(
        &mut self,
        c: &'p Contract<'a>,
        f: &'p Func<'a>,
        args: Vec<Val>,
        span: Span,
        library: bool,
    ) -> R<Vec<Val>> {
        // An unbounded spec function's applications are mathematical integers: code that calls
        // it, however the call resolves, would compute a machine word instead.
        if !self.spec && f.unbounded {
            return Err((
                span,
                "a @custom:unbounded spec function is for specs only: code may not call it".into(),
            ));
        }
        // A recursive call of a function with a termination measure, made from its own body:
        // the measure, at the function's entry, is >= 0 and greater than at the call's arguments
        // (with the state as it is at the call, where the callee starts).
        let mut measured = false;
        if !self.spec
            && let Some(dec) = &f.decreases
            && f.spec_body.is_none()
        {
            // The same declaration, not only the same name: an overload of the name is another
            // function, and a call of it is no recursion (a synthetic function, with no span,
            // goes by its name).
            let key = (f.contract.clone(), f.name.clone());
            let same = |k: &(String, String), sp: Option<Span>| {
                *k == key
                    && (f.span.is_dummy() || sp.is_none_or(|sp| sp.is_dummy() || sp == f.span))
            };
            let inside = match self.unfolding.last() {
                Some(k) => same(k, self.unfolding_spans.last().copied()),
                None => self.cur_fn.as_ref().is_some_and(|k| same(k, self.cur_fn_span)),
            };
            if inside {
                // Only a call of the very declaration being proved, outside any inlined call,
                // is a step of the induction on its own measure.
                measured =
                    self.unfolding.is_empty() && self.cur_func.is_some_and(|g| std::ptr::eq(g, f));
                let Some(entry) = self.old.clone() else {
                    return Err((
                        span,
                        format!(
                            "the decreases measure of recursive `{}` needs its entry state",
                            f.name
                        ),
                    ));
                };
                let now = std::mem::replace(&mut self.env, entry);
                let d0 = self.eval_spec(dec.expr);
                self.env = now;
                let d0 = d0?.t;
                let mut saved = vec![];
                for ((n, ty), a) in self.keyed_params(f).into_iter().zip(&args) {
                    let v = Var {
                        ty: ty.clone(),
                        t: Self::coerce(&ty, a.clone()).t,
                        len: a.len.clone(),
                    };
                    saved.push((n.clone(), self.env.insert(n, v)));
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
        if let Some(why) = self.shared_by_name(c) {
            return Err((span, why));
        }
        if !self.spec && f.has_contract() {
            // replaced by its contract: what it does to pinned instances is unknown
            self.forget_foreign();
        }
        if self.spec
            && let Some(log) = &mut self.call_log
        {
            log.push((span, c, f));
        }
        if self.spec && f.opaque && !self.reveal.is_some_and(|r| std::ptr::eq(r, f)) {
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
                    // Its body is more than one `return`, which the spec does not read: say so,
                    // since a claim that rests on what the body computes cannot be proved.
                    if f.item.body.is_some() {
                        self.warn(
                            format!(
                                "`{}` is uninterpreted in this spec, because its body is more than a single `return`: the spec knows only that equal arguments give equal results, so a claim about its value may fail spuriously; state it with a body-level `@custom:assert`, or make `{}` a single-expression function",
                                f.name, f.name
                            ),
                            Some(self.prog.spec_site(span)),
                        );
                    }
                    let ret = ret.unwrap();
                    let fname = Self::pure_fn_name(c, f);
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
            for ((n, ty), a) in self.keyed_params(f).iter().zip(&args) {
                let a = Self::bind_as(ty, a, span)?;
                self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
            }
            // the body's names are the callee's: its contract's functions and constants
            let saved_c = std::mem::replace(&mut self.c, c);
            let r = self.eval(body);
            self.c = saved_c;
            self.env = saved;
            let mut v = r?;
            if let Some((_, ty)) = f.rets.first() {
                v = Self::bind_as(ty, &v, span)?;
                v.ty = ty.clone();
            }
            return Ok(vec![v]);
        }
        let saved_env = std::mem::take(&mut self.env);
        let saved_aliases = std::mem::take(&mut self.aliases);
        let saved_slocals = std::mem::take(&mut self.slocals);
        let (cd, names) = self.frame_of(f.item);
        let saved_cd = std::mem::replace(&mut self.cd_params, cd);
        let saved_names = std::mem::replace(&mut self.frame_names, names);
        let saved_shared = std::mem::take(&mut self.mem_shared);
        let saved_alias_env = std::mem::take(&mut self.alias_env);
        let saved_raw_enums = std::mem::take(&mut self.raw_enums);
        let saved_old = self.old.take();
        let saved_c = std::mem::replace(&mut self.c, c);
        let caller_lib = saved_c.kind == ast::ContractKind::Library;
        // The callee sees the caller's state, never a caller local that shadows it.
        let caller_store = Self::storage_view(&saved_env);
        for (k, v) in &caller_store {
            if k.contains('.') || k == "this" || (!library && c.state.iter().any(|s| &s.name == k))
            {
                self.env.insert(k.clone(), v.clone());
            } else if library && !caller_lib && saved_c.state.iter().any(|s| &s.name == k) {
                // the caller's state stays live, out of reach of the library's names
                self.env.insert(format!("@host.{k}"), v.clone());
            }
        }
        for ((n, ty), a) in self.keyed_params(f).iter().zip(&args) {
            let a = Self::coerce(ty, Self::bind_as(ty, a, span)?);
            self.shadow(n);
            self.env.insert(n.clone(), Var { ty: ty.clone(), t: a.t, len: a.len });
        }
        let result = (|| -> R<Vec<Val>> {
            if f.has_contract() {
                for r in &f.requires {
                    let v = self.eval_spec(r.expr)?;
                    self.check(
                        &v.t,
                        &format!("precondition of `{}` not satisfied", f.name),
                        span,
                        Some(r),
                    );
                }
                // An entry point's contract was proved from a state satisfying the contract
                // invariants: an internal call of it owes them too.
                if f.is_entry() && !library {
                    let c = self.c;
                    let mut items = vec![];
                    for inv in &c.invariants {
                        items.push((self.eval_state_spec(inv.expr)?.t, inv));
                    }
                    let kind = format!(
                        "contract invariant must hold at an internal call of entry point `{}` (its contract assumes it)",
                        f.name
                    );
                    self.check_invs(items, &kind, span);
                }
                // Its body is not executed here, so whether it reverts is known only through
                // its succeeds-if: without one, the call may revert. A callee that can call back
                // into the function being proved would make that proof rest on itself (and the
                // recursion need not end), so such a call may revert too.
                // A recursive call whose measure is proved to decrease (`measured`) may take
                // the callee's succeeds-if: by induction on the measure, it holds there.
                // A succeeds-if that holds only up to a `@custom:succeeds-to-here` statement says
                // nothing of the rest of the callee.
                if f.succeeds.is_empty()
                    || (self.reaches_current(f) && !measured)
                    || self.has_mark(f)
                {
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
                self.old = Some(self.env.clone());
                let under_lock = if library { None } else { self.modset_under_lock(f) };
                let keep_invs = under_lock.as_ref().and_then(|(_, own)| own.clone());
                if let Some(ms) = under_lock
                    .map(|(ms, _)| Some(ms))
                    .unwrap_or_else(|| self.modset(f, &mut FxHashSet::default()))
                    .map(Some)
                    .unwrap_or_else(|| {
                        Some(
                            c.state
                                .iter()
                                .filter(|s| !s.constant && !s.immutable)
                                .map(|s| s.name.clone())
                                .collect(),
                        )
                    })
                {
                    for n in ms {
                        if let Some(sv) = c.state.iter().find(|s| s.name == n) {
                            let v = self.fresh_var(&n, &sv.ty);
                            let k = self.skey(&n);
                            self.env.insert(k, v);
                        } else if let Some(hv) = self.env.get(&format!("@host.{n}")).cloned() {
                            // raw/transient storage a library writes with sstore/tstore
                            let v = self.fresh_var(&n, &hv.ty);
                            self.env.insert(format!("@host.{n}"), v);
                        }
                    }
                }
                if let Some(own) = keep_invs {
                    let c = self.c;
                    for inv in &c.invariants {
                        if self.spec_state_names(inv.expr).iter().all(|n| !own.contains(n)) {
                            let v = self.eval_state_spec(inv.expr)?;
                            self.assume(&v.t);
                        }
                    }
                }
                if library && !f.trusted {
                    self.havoc_lib_summary_writes(f);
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
                let keyed = self.keyed_params(f);
                if !f.is_static() {
                    for (i, p) in f.item.header.parameters.iter().enumerate() {
                        if p.data_location == Some(ast::DataLocation::Storage) {
                            let (n, ty) = &keyed[i];
                            let v = self.fresh_var(n, ty);
                            self.env.insert(n.clone(), v);
                        }
                    }
                }
                // memory reference parameters the body may write: the caller's object takes the
                // callee's final value, known only through the ensures (old(p) is the value
                // before the call)
                for (i, p) in f.item.header.parameters.iter().enumerate() {
                    let (n, ty) = &keyed[i];
                    if Self::mem_ref_param(p, ty) && self.mem_param_written(f, &f.params[i].0) {
                        let v = self.fresh_var(n, ty);
                        self.env.insert(n.clone(), v);
                    }
                }
                for (n, ty) in &self.keyed_rets(f) {
                    let v = self.fresh_var(n, ty);
                    self.shadow(n);
                    self.env.insert(n.clone(), v);
                }
                // The callee's calls run in this frame: its last one, which only its
                // postconditions describe, is now the frame's latest (its own proof checked
                // that it makes exactly one where they read it).
                if self.env.contains_key(RD_N) || f.ensures.iter().any(|en| rd_mentioned(&en.text))
                {
                    if !self.env.contains_key(RD_N) {
                        self.rd_start();
                    }
                    self.rd_note(None);
                }
                let keys = self.ret_keys(f);
                let saved_rets = std::mem::replace(&mut self.rets, keys);
                self.rd_spec = RdSpec::Summary;
                for en in &f.ensures {
                    let v = self.eval_spec(en.expr);
                    if v.is_err() {
                        self.rets = saved_rets.clone();
                    }
                    let v = v?;
                    self.assume(&v.t);
                }
                self.rd_spec = RdSpec::Off;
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
                for (n, ty) in &self.keyed_rets(f) {
                    let z = self.zero_var(ty);
                    self.shadow(n);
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
                self.unfolding_spans.push(f.span);
                self.old = Some(self.env.clone());
                for (n, ty) in &self.keyed_rets(f) {
                    let z = self.zero_var(ty);
                    self.shadow(n);
                    self.env.insert(n.clone(), z);
                }
                for (p, k) in f.item.header.returns().iter().zip(self.ret_keys(f)) {
                    if p.data_location == Some(ast::DataLocation::Storage) {
                        self.slocals.insert(k);
                    }
                }
                self.frames.push(Frame { rets: self.keyed_rets(f), exits: vec![] });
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
                self.unfolding_spans.pop();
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
            let ret_keys = self.ret_keys(f);
            for (p, k) in f.item.header.returns().iter().zip(&ret_keys) {
                if p.data_location != Some(ast::DataLocation::Storage) {
                    continue;
                }
                if let Some(t) = self.aliases.get(k).copied() {
                    // capture the callee's own names the location is built from
                    let mut cap = self.alias_env.get(k).cloned().unwrap_or_default();
                    let mut ids = vec![];
                    walk::sub_exprs(t, &mut |x| {
                        if let ExprKind::Ident(i) = &x.kind {
                            ids.push(*i);
                        }
                    });
                    let mut ok = true;
                    for id in ids {
                        let i = self.key(&id);
                        if cap.contains_key(&i) || c.state.iter().any(|s| s.name == i) {
                            continue;
                        }
                        if self.aliases.contains_key(&i) {
                            ok = false;
                        } else if let Some(v) = self.env.get(&i) {
                            cap.insert(i, v.clone());
                        }
                    }
                    if ok && !library {
                        ra = Some((t, cap));
                    }
                }
                break;
            }
            self.ret_alias_out = ra;
            for (n, _) in &self.keyed_rets(f) {
                self.check_raw_enum(n, span)?;
            }
            for ((n, _), k) in f.rets.iter().zip(&ret_keys) {
                match self.aliases.get(k).copied() {
                    // a storage return variable pointed somewhere: its current value
                    Some(t) => out.push(self.eval(t)?),
                    None => out.push(
                        self.env
                            .get(k)
                            .cloned()
                            .ok_or((span, format!("return value `{n}` is unset")))?,
                    ),
                }
            }
            let pkeys = self.param_keys(f);
            for (i, p) in f.item.header.parameters.iter().enumerate() {
                if Self::writes_back(p, &f.params[i].1) {
                    out.push(self.env[&pkeys[i]].clone());
                }
            }
            Ok(out)
        })();
        let callee_env = std::mem::replace(&mut self.env, saved_env);
        self.raw_enums = saved_raw_enums;
        self.aliases = saved_aliases;
        self.slocals = saved_slocals;
        self.cd_params = saved_cd;
        self.frame_names = saved_names;
        self.mem_shared = saved_shared;
        self.alias_env = saved_alias_env;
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
        // The callee's state (not its locals of a state variable's name) becomes the caller's
        // state (not the caller's locals of that name).
        let callee_store = Self::storage_view(&callee_env);
        self.with_storage(|s| {
            for (k, v) in callee_store {
                if let Some(n) = k.strip_prefix("@host.").filter(|_| !caller_lib) {
                    if s.env.contains_key(n) {
                        s.env.insert(n.to_string(), v);
                    }
                } else if s.env.contains_key(&k)
                    && (k.contains('.') || (!library && c.state.iter().any(|s| s.name == k)))
                {
                    s.env.insert(k, v);
                }
            }
            Ok(())
        })?;
        Ok(rets)
    }

    /// The name of the uninterpreted function a pure function `f` of `c` stands for in specs:
    /// `|fn.C.f(T..)|` by its parameter types as the verifier lowers them, with its
    /// declaration added when another function of `c` of that name lowers to the same types
    /// (an override, or overloads on a user-defined value type, a contract type and an
    /// address), so that two declarations never share one.
    fn pure_fn_name(c: &Contract<'a>, f: &Func<'a>) -> String {
        let sig = |g: &Func<'a>| g.params.iter().map(|p| p.1.name()).collect::<Vec<_>>().join(",");
        let s = sig(f);
        let base = format!("fn.{}.{}({s})", c.name, f.name);
        let shared = f.span.is_dummy()
            || c.funcs
                .iter()
                .chain(&c.overridden)
                .any(|g| g.name == f.name && g.span != f.span && sig(g) == s);
        if shared {
            format!("|{base}@{}.{}|", f.contract, f.span.lo().0)
        } else {
            format!("|{base}|")
        }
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
            || f.span.is_dummy()
            || !self.deterministic(f, &mut FxHashSet::default())
        {
            return None;
        }
        let ret = f.rets[0].1.clone();
        let fname = Self::pure_fn_name(c, f);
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
    fn det_app(&mut self, _c: &'p Contract<'a>, f: &'p Func<'a>, args: &[Val]) -> Option<String> {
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
        // Keyed by the declaration (its contract and item span), not the running contract's name
        // of it: a base's function and its override are different functions.
        let fname =
            format!("|det.{}.{}({}).{}|", f.contract, f.name, sig.join(","), f.span.lo().to_u32());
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
        // Each declaration once: by its contract and item, as overloads share a name.
        if f.span.is_dummy() {
            return false;
        }
        if !seen.insert(format!("{}@{}", f.contract, f.span.lo().0)) {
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
        // its pointer, which depends on what was allocated before: `mload(p)` is a length only
        // where every declaration of `p` is a dynamic memory array (`arrs`), and the words are
        // its values only where its elements are value types (`vals`); of a struct it reads a
        // field, which may be a pointer.
        struct Mem<'m> {
            all: &'m FxHashSet<String>,
            arrs: &'m FxHashSet<String>,
            vals: &'m FxHashSet<String>,
        }
        fn asm_arith(b: &ast::yul::Block<'_>, mem: &Mem<'_>, ok: &mut bool) {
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
            // mload(p) for a dynamic memory array p
            fn len_of(e: &ast::yul::Expr<'_>, mem: &Mem<'_>) -> Option<String> {
                call(e, "mload", 1).and_then(|a| path(&a[0])).filter(|p| mem.arrs.contains(p))
            }
            fn words(e: &ast::yul::Expr<'_>, mem: &Mem<'_>) -> bool {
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
                mem.vals.contains(&p) && n.as_deref() == Some(p.as_str())
            }
            fn ex(e: &ast::yul::Expr<'_>, mem: &Mem<'_>, ok: &mut bool) {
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
                        if p.segments().iter().any(|s| mem.all.contains(s.as_str())) {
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
                    // Assigning a reference sets the address it holds, so a target that is a
                    // reference makes the function no function of its arguments either.
                    K::AssignSingle(t, e) => {
                        *ok &= !mem.all.contains(t.first().as_str());
                        ex(e, mem, ok);
                    }
                    K::AssignMulti(ts, e) => {
                        *ok &= ts.iter().all(|t| !mem.all.contains(t.first().as_str()));
                        ex(e, mem, ok);
                    }
                    K::Expr(e) => ex(e, mem, ok),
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
        // a function-typed local or parameter of that name holds any function.
        let ptrs = Self::fn_ptr_names(f.item);
        // every variable the function declares, which may hide a library's name.
        let vars = Self::var_names(f.item);
        let refs = Self::ref_names(f.item);
        // a state variable that is no constant (an immutable the constructor has yet to set,
        // say) is no argument.
        let state_var = |n: &str| {
            owner.into_iter().chain([self.c]).any(|c| {
                c.state.iter().any(|s| !s.constant && crate::hir::Names::name_of(&s.name) == n)
            })
        };
        // The variables that hold memory pointers (reference-type parameters and locals).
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
        // Each name's declarations: whether each is a dynamic memory array, and whether its
        // elements are value types (a parameter or return by its type, a local as written).
        let value_ty = |t: &Ty| {
            matches!(
                t,
                Ty::Uint(_)
                    | Ty::Int(_)
                    | Ty::Bytes(_)
                    | Ty::Addr
                    | Ty::Contract(_)
                    | Ty::Enum(..)
                    | Ty::Bool
            )
        };
        let mut decls: Vec<(String, bool, bool)> = f
            .params
            .iter()
            .chain(&f.rets)
            .map(|(n, t)| match t {
                Ty::Arr(e, None) => (n.clone(), true, value_ty(e)),
                _ => (n.clone(), false, false),
            })
            .collect();
        let local = |v: &ast::VariableDefinition<'_>| -> (bool, bool) {
            match &v.ty.kind {
                ast::TypeKind::Array(a)
                    if a.size.is_none()
                        && matches!(v.data_location, Some(ast::DataLocation::Memory)) =>
                {
                    let value = matches!(
                        &a.element.kind,
                        ast::TypeKind::Elementary(e)
                            if !matches!(e, ast::ElementaryType::String | ast::ElementaryType::Bytes)
                    );
                    (true, value)
                }
                _ => (false, false),
            }
        };
        for s in body.stmts.iter() {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => {
                    if let Some(n) = v.name {
                        let (arr, val) = local(v);
                        decls.push((n.as_str().to_string(), arr, val));
                        if reference(v) {
                            mem.insert(n.as_str().to_string());
                        }
                    }
                }
                StmtKind::DeclMulti(vs, _) => {
                    for v in vs.iter().filter_map(|v| v.as_ref().unspan()) {
                        if let Some(n) = v.name {
                            let (arr, val) = local(v);
                            decls.push((n.as_str().to_string(), arr, val));
                            if reference(v) {
                                mem.insert(n.as_str().to_string());
                            }
                        }
                    }
                }
                _ => {}
            });
        }
        let only = |n: &String, k: fn(&(String, bool, bool)) -> bool| {
            decls.iter().filter(|d| d.0 == *n).all(k)
        };
        let arrs: FxHashSet<String> = mem.iter().filter(|n| only(n, |d| d.1)).cloned().collect();
        let vals: FxHashSet<String> =
            arrs.iter().filter(|n| only(n, |d| d.1 && d.2)).cloned().collect();
        // Every reference of the function (memory, calldata or storage, see `ref_names`), not only
        // its memory variables, is an address no argument fixes.
        let all: FxHashSet<String> = mem.iter().chain(refs.iter()).cloned().collect();
        let mem = Mem { all: &all, arrs: &arrs, vals: &vals };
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
                        ExprKind::Ident(i) if state_var(i.as_str()) => ok = false,
                        // A new memory array or bytes is fresh memory; a contract creation
                        // runs outside code.
                        ExprKind::New(t) if matches!(t.kind, ast::TypeKind::Custom(_)) => {
                            ok = false
                        }
                        ExprKind::New(_) => {}
                        ExprKind::Call(callee, args) => {
                            let n = args.len();
                            match &callee.peel_parens().kind {
                                ExprKind::Ident(i) => {
                                    // the running contract's override of a virtual function may
                                    // be what runs.
                                    let named: Vec<&'p Func<'a>> = owner
                                        .map(|c| &c.funcs[..])
                                        .unwrap_or(&[])
                                        .iter()
                                        .chain(&self.c.funcs)
                                        .chain(free)
                                        .filter(|g| g.name == i.as_str() && g.params.len() == n)
                                        .collect();
                                    // With no function of that name, only a call through a
                                    // variable (a function pointer) is not deterministic; an
                                    // error, event or conversion is.
                                    let n = i.as_str();
                                    let state =
                                        owner.is_some_and(|c| c.state.iter().any(|s| s.name == n));
                                    if ptrs.contains(n)
                                        || (named.is_empty() && !self.names_no_pointer(n) && state)
                                    {
                                        ok = false;
                                    }
                                    callees.extend(named);
                                }
                                ExprKind::Member(b, m) => {
                                    match self.member_callees(&vars, callee, b, m.as_str(), n) {
                                        Some(gs) => callees.extend(gs),
                                        None => ok = false,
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

    /// The functions a member call `b.m(..)` with `n` arguments in a deterministic function
    /// may run, when each is an internal library or free function; None when it may be anything
    /// else (an external call, a call through a function-typed field). `abi`'s encoders and
    /// decoder run no function. With the compiler's names, the function its callee resolves to;
    /// without them, a call `L.m(..)` of a library `L` that no variable's name hides, as
    /// any of `L`'s functions of that name and arity.
    fn member_callees(
        &self,
        vars: &FxHashSet<String>,
        callee: &'a Expr<'a>,
        b: &'a Expr<'a>,
        m: &str,
        n: usize,
    ) -> Option<Vec<&'p Func<'a>>> {
        let internal = |g: &Func<'a>| {
            matches!(
                g.item.header.visibility(),
                None | Some(ast::Visibility::Internal | ast::Visibility::Private)
            )
        };
        let base = match &b.peel_parens().kind {
            ExprKind::Ident(l) => Some(l.as_str()),
            _ => None,
        };
        // a name no variable takes: the function's own, or a state variable or constant.
        let free_name = |l: &str| {
            !vars.contains(l)
                && !self
                    .prog
                    .contracts
                    .iter()
                    .any(|c| c.state.iter().any(|s| crate::hir::Names::name_of(&s.name) == l))
        };
        if let Some(names) = &self.prog.names {
            let Some(item) = names.callee(callee.span).map(|c| c.item) else {
                return (base == Some("abi") && free_name("abi") && self.prog.global("abi"))
                    .then(Vec::new);
            };
            let g = self
                .prog
                .contracts
                .iter()
                .filter(|c| c.kind == ast::ContractKind::Library)
                .flat_map(|c| c.funcs.iter())
                .find(|g| !item.is_dummy() && g.span == item && g.name == m)?;
            return internal(g).then(|| vec![g]);
        }
        let l = base.filter(|l| free_name(l))?;
        if l == "abi" && self.prog.global(l) {
            return Some(vec![]);
        }
        let lib = self.prog.contract(l).filter(|c| c.kind == ast::ContractKind::Library)?;
        let gs: Vec<&'p Func<'a>> =
            lib.funcs.iter().filter(|g| g.name == m && g.params.len() == n).collect();
        (!gs.is_empty() && gs.iter().all(|g| internal(g))).then_some(gs)
    }

    /// The names of every variable function `item` declares: parameters, returns and locals.
    /// The names of the variables `item` declares with a data location (memory, calldata or
    /// storage references), whose values in assembly are addresses.
    fn ref_names(item: &'a ast::ItemFunction<'a>) -> FxHashSet<String> {
        let name = |v: &ast::VariableDefinition<'_>| {
            v.data_location.is_some().then(|| v.name.map(|n| n.as_str().to_string())).flatten()
        };
        let mut names: FxHashSet<String> = item
            .header
            .parameters
            .iter()
            .chain(item.header.returns().iter())
            .filter_map(name)
            .collect();
        for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => names.extend(name(v)),
                StmtKind::DeclMulti(vs, _) => {
                    names.extend(vs.iter().filter_map(|v| v.as_ref().unspan()).filter_map(&name))
                }
                _ => {}
            });
        }
        names
    }

    fn var_names(item: &'a ast::ItemFunction<'a>) -> FxHashSet<String> {
        let name = |v: &ast::VariableDefinition<'_>| v.name.map(|n| n.as_str().to_string());
        let mut names: FxHashSet<String> = item
            .header
            .parameters
            .iter()
            .chain(item.header.returns().iter())
            .filter_map(name)
            .collect();
        for s in item.body.iter().flat_map(|b| b.stmts.iter()) {
            walk::all_stmts(s, &mut |s| match &s.kind {
                StmtKind::DeclSingle(v) => names.extend(name(v)),
                StmtKind::DeclMulti(vs, _) => {
                    names.extend(vs.iter().filter_map(|v| v.as_ref().unspan()).filter_map(&name))
                }
                StmtKind::Try(t) => {
                    names.extend(t.clauses.iter().flat_map(|c| c.args.iter()).filter_map(&name))
                }
                _ => {}
            });
        }
        names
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
        on_stack + usize::from(self.cur_fn.as_ref().is_some_and(|(_, n)| *n == f.name))
    }

    /// Whether internal function f is, or can call back into, the function being verified.
    /// Calls are matched by name alone, over every contract's functions and the modifiers they
    /// use, which can only find more paths.
    fn reaches_current(&self, f: &'p Func<'a>) -> bool {
        let Some((_, cf)) = self.cur_fn.clone() else { return false };
        f.name == cf || self.calls_reach(self.fn_stmts(f), &cf, &mut FxHashSet::default())
    }

    fn calls_reach(
        &self,
        stmts: Vec<&'a Stmt<'a>>,
        target: &str,
        seen: &mut FxHashSet<String>,
    ) -> bool {
        let mut calls: Vec<String> = vec![];
        // A call through a function pointer may run any function referenced as a value.
        let mut ptr_call = false;
        let is_fn = |n: &str| {
            self.prog
                .contracts
                .iter()
                .any(|c| c.funcs.iter().chain(c.overridden.iter()).any(|g| g.name == n))
        };
        for s in &stmts {
            walk::all_stmts(s, &mut |s| {
                walk::stmt_exprs(s, &mut |e| {
                    walk::sub_exprs(e, &mut |x| match &x.kind {
                        ExprKind::Call(c, _) => match &c.peel_parens().kind {
                            ExprKind::Ident(i) => {
                                ptr_call |= !is_fn(i.as_str()) || self.var_named(i.as_str());
                                calls.push(i.as_str().to_string());
                            }
                            ExprKind::Member(_, m) => calls.push(m.as_str().to_string()),
                            ExprKind::New(_) | ExprKind::Type(_) => {}
                            _ => ptr_call = true,
                        },
                        // A function named as a value (a pointer's target) may be called.
                        ExprKind::Ident(i) => calls.push(i.as_str().to_string()),
                        _ => {}
                    })
                });
            });
        }
        if calls.iter().any(|n| n == target) || ptr_call && self.fn_value_named(target) {
            return true;
        }
        for n in calls {
            if !seen.insert(n.clone()) {
                continue;
            }
            for c in &self.prog.contracts {
                for g in c.funcs.iter().chain(c.overridden.iter()).filter(|g| g.name == n) {
                    if self.calls_reach(self.fn_stmts(g), target, seen) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether some function of the program names function `n` other than as the callee of a
    /// call: a function pointer may then hold it.
    fn fn_value_named(&self, n: &str) -> bool {
        let mut found = false;
        for c in &self.prog.contracts {
            for g in c.funcs.iter().chain(c.overridden.iter()) {
                for s in self.fn_stmts(g) {
                    walk::all_stmts(s, &mut |s| {
                        walk::stmt_exprs(s, &mut |e| {
                            let mut callees: FxHashSet<Span> = FxHashSet::default();
                            walk::sub_exprs(e, &mut |x| {
                                if let ExprKind::Call(c, _) = &x.kind {
                                    callees.insert(c.peel_parens().span);
                                }
                            });
                            walk::sub_exprs(e, &mut |x| {
                                if let ExprKind::Ident(i) = &x.kind
                                    && i.as_str() == n
                                    && !callees.contains(&x.span)
                                {
                                    found = true;
                                }
                            });
                        });
                    });
                }
            }
            for sv in &c.state {
                if let Some(init) = sv.init {
                    walk::sub_exprs(init, &mut |x| {
                        found |= matches!(&x.kind, ExprKind::Ident(i) if i.as_str() == n);
                    });
                }
            }
        }
        found
    }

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

    /// An implicit conversion of v to type ty: a `bytesM` widens to a wider `bytesN` by padding
    /// on the right. Every other implicit conversion keeps the value.
    /// Whether value `v` may be stored where a value of type `ty` goes, as far as reals are
    /// concerned: when either holds a real, `v` has the type after the implicit conversion.
    fn real_fits(ty: &Ty, v: &Val) -> bool {
        !(ty.has_real() || v.ty.has_real()) || &Self::coerce(ty, v.clone()).ty == ty
    }

    /// Value `a` bound where a value of type `ty` goes (a parameter, a result). Where either
    /// holds a real, `a` must have type `ty` after the implicit conversion, at any depth: a real
    /// comes from an integer only, and a mapping to reals is no mapping to integers. A binding
    /// that would only relabel the value's sort is refused, since the solver would read a real's
    /// term as an integer's (or the reverse) and the proof would rest on that confusion.
    fn bind_as(ty: &Ty, a: &Val, span: Span) -> R<Val> {
        if !(ty.has_real() || a.ty.has_real()) {
            return Ok(a.clone());
        }
        if !Self::real_fits(ty, a) {
            return Err((
                span,
                format!(
                    "a value of type {} where one of type {} goes: a real converts from an integer only",
                    a.ty.name(),
                    ty.name()
                ),
            ));
        }
        Ok(Self::coerce(ty, a.clone()))
    }

    fn coerce(ty: &Ty, v: Val) -> Val {
        match (ty, &v.ty) {
            // An integer as a rational; nothing else is one.
            (Ty::Real, Ty::Uint(_) | Ty::Int(_) | Ty::Lit) => {
                Var { ty: Ty::Real, t: format!("(to_real {})", v.t), len: None }
            }
            // A string literal converts to `bytesN` implicitly too, its bytes left-aligned.
            (Ty::Bytes(n), Ty::Opaque) if let Some(t) = Self::str_bytes(*n as usize, &v.t) => {
                Var { ty: ty.clone(), t, len: None }
            }
            (Ty::Bytes(n), Ty::Bytes(m)) if n > m => Var {
                ty: ty.clone(),
                t: format!("(* {} {})", v.t, num(&pow2((n - m) as u32))),
                len: v.len,
            },
            _ => v,
        }
    }

    /// The `bytesN` value (N in bits) of the string literal term t, when its bytes fit.
    fn str_bytes(n: usize, t: &str) -> Option<String> {
        let hex = t.strip_prefix("|str.")?.strip_suffix('|')?;
        if hex.len() * 4 > n {
            return None;
        }
        let b = BigInt::parse_bytes(hex.as_bytes(), 16).unwrap_or_default();
        Some(num(&(b * pow2((n - hex.len() * 4) as u32))))
    }

    /// Two operands of one operator, the narrower `bytesN` widened to the other's type.
    fn widen_pair(a: Val, b: Val) -> (Val, Val) {
        match (&a.ty, &b.ty) {
            (Ty::Real, Ty::Real) => (a, b),
            (Ty::Real, _) | (_, Ty::Real) => {
                (Self::coerce(&Ty::Real, a), Self::coerce(&Ty::Real, b))
            }
            (Ty::Bytes(_), Ty::Opaque) => {
                let ty = a.ty.clone();
                (a, Self::coerce(&ty, b))
            }
            (Ty::Opaque, Ty::Bytes(_)) => {
                let ty = b.ty.clone();
                (Self::coerce(&ty, a), b)
            }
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
    fn index_capture(&mut self, e: &'a Expr<'a>) -> R<Option<Env>> {
        let mut ids: Vec<(String, Span)> = vec![];
        let mut pins: Vec<&'a Expr<'a>> = vec![];
        let mut cur = e.peel_parens();
        loop {
            match &cur.kind {
                ExprKind::Member(b, _) => cur = b.peel_parens(),
                ExprKind::Index(b, k) => {
                    if let IndexKind::Index(Some(i)) = k {
                        // An index without effects is evaluated once, where the location is
                        // bound, and that value stands for it at every use (see `pin_key`).
                        let mut plain = true;
                        walk::sub_exprs(i, &mut |x| {
                            plain &= !matches!(
                                &x.kind,
                                ExprKind::Assign(..) | ExprKind::Call(..) | ExprKind::Delete(_)
                            ) && !matches!(&x.kind, ExprKind::Unary(op, _) if matches!(
                                op.kind,
                                UnOpKind::PreInc | UnOpKind::PostInc | UnOpKind::PreDec | UnOpKind::PostDec
                            ));
                        });
                        if plain {
                            pins.push(i);
                        }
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
        for (n, span) in &ids {
            if self.aliases.contains_key(&self.key_at(n, *span)) {
                return Err((
                    *span,
                    format!(
                        "storage location indexed through storage pointer `{n}` is not supported"
                    ),
                ));
            }
        }
        for i in &pins {
            let v = self.eval(i)?;
            cap.insert(Self::pin_key(i), v);
        }
        // Indices with effects are evaluated again at each use, from the names they read as
        // they were here: an index that reads the location's own root would then read it as it
        // was here too, and the location's own writes would be lost when it is put back.
        let roots = walk::root(e);
        let pinned: FxHashSet<Span> = pins.iter().map(|i| i.span).collect();
        let mut fallback: Vec<(String, Span)> = vec![];
        let mut cur = e.peel_parens();
        loop {
            match &cur.kind {
                ExprKind::Member(b, _) => cur = b.peel_parens(),
                ExprKind::Index(b, k) => {
                    if let IndexKind::Index(Some(i)) = k
                        && !pinned.contains(&i.span)
                    {
                        walk::sub_exprs(i, &mut |x| {
                            if let ExprKind::Ident(id) = &x.kind {
                                fallback.push((id.as_str().to_string(), x.span));
                            }
                        });
                    }
                    cur = b.peel_parens();
                }
                _ => break,
            }
        }
        for (n, span) in fallback {
            if roots.contains(&n) {
                return Err((
                    span,
                    format!(
                        "storage location whose index both has effects and reads its own root `{n}` is not supported"
                    ),
                ));
            }
            if self.aliases.contains_key(&self.key_at(&n, span)) {
                return Err((
                    span,
                    format!(
                        "storage location indexed through storage pointer `{n}` is not supported"
                    ),
                ));
            }
            let k = self.key_at(&n, span);
            if let Some(v) = self.env.get(&k) {
                cap.insert(k, v.clone());
            }
        }
        Ok((!cap.is_empty()).then_some(cap))
    }

    /// The key under which a captured storage location holds the value of its index expression
    /// `e`, evaluated once where the location was bound.
    fn pin_key(e: &Expr<'_>) -> String {
        format!("#pin:{:x}", std::ptr::from_ref(e).addr())
    }

    /// The value of index expression `idx`: the one captured where its location was bound, if
    /// any, the one pinned by the compound assignment being evaluated, or else its value now.
    fn eval_index(&mut self, idx: &'a Expr<'a>) -> R<Val> {
        if let Some(v) = self.env.get(&Self::pin_key(idx)) {
            return Ok(v.clone());
        }
        let addr = std::ptr::from_ref(idx).addr();
        if !self.lvalue_pins.iter().rev().any(|p| p.targets.contains(&addr)) {
            return self.eval(idx);
        }
        if let Some(v) = self
            .lvalue_pins
            .iter()
            .rev()
            .find(|p| p.targets.contains(&addr))
            .and_then(|p| p.values.get(&addr))
        {
            return Ok(v.clone());
        }
        let v = self.eval(idx)?;
        if let Some(p) = self.lvalue_pins.iter_mut().rev().find(|p| p.targets.contains(&addr)) {
            p.values.insert(addr, v.clone());
        }
        Ok(v)
    }

    /// Collects the index expressions directly on the lvalue chain `e`, following storage
    /// pointers, whose values a compound assignment pins when it reads the location.
    fn collect_lvalue_indices(
        &self,
        e: &'a Expr<'a>,
        targets: &mut FxHashSet<usize>,
        seen: &mut FxHashSet<usize>,
    ) {
        let e = e.peel_parens();
        if !seen.insert(std::ptr::from_ref(e).addr()) {
            return;
        }
        match &e.kind {
            ExprKind::Ident(id) => {
                if let Some(t) = self.aliases.get(&self.key(id)).copied() {
                    self.collect_lvalue_indices(t, targets, seen);
                }
            }
            ExprKind::Member(base, _) => self.collect_lvalue_indices(base, targets, seen),
            ExprKind::Index(base, k) => {
                if let IndexKind::Index(Some(idx)) = k {
                    targets.insert(std::ptr::from_ref(&**idx).addr());
                }
                self.collect_lvalue_indices(base, targets, seen);
            }
            _ => {}
        }
    }

    /// Runs `f` with the lvalue chain's index expressions evaluated at most once: the first
    /// evaluation during `f` is kept for the later write `f` makes to the same location.
    fn with_lvalue_pins<T>(&mut self, l: &'a Expr<'a>, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let mut targets = FxHashSet::default();
        let mut seen = FxHashSet::default();
        self.collect_lvalue_indices(l, &mut targets, &mut seen);
        self.lvalue_pins.push(LValuePins { targets, values: FxHashMap::default() });
        let r = f(self);
        self.lvalue_pins.pop();
        r
    }

    /// Runs f with the variables of cap set to their captured values, then restores them.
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
        &mut self,
        f: &'p Func<'a>,
        args: &[&'a Expr<'a>],
        span: Span,
    ) -> R<Vec<Option<Env>>> {
        let mut caps = vec![];
        let mut roots: Vec<String> = vec![];
        // Memory arguments are written back too: one object passed twice would be written back
        // twice, the later copy winning, while the callee's writes through either name were
        // visible through the other.
        let mut mem_roots: Vec<(String, String)> = vec![];
        for (i, p) in f.item.header.parameters.iter().enumerate() {
            if i < args.len() && Self::mem_ref_param(p, &f.params[i].1) {
                for r in self.roots(args[i]) {
                    let pn = f.params[i].0.clone();
                    // The callee's write through its parameter reaches every reference that
                    // shares the argument's memory, which the copy written back does not.
                    if self.mem_shared.iter().any(|m| Self::any_named(&r, m))
                        && self.mem_param_written(f, &pn)
                        && !self.mem_havoc_call(f)
                    {
                        let r = crate::hir::Names::display(Self::unq(&r));
                        return Err((
                            span,
                            format!(
                                "memory argument `{r}` of `{}` may share its memory with another reference, and `{}` writes it",
                                f.name, f.name
                            ),
                        ));
                    }
                    if let Some((_, other)) = mem_roots
                        .iter()
                        .find(|(x, _)| Self::any_named(x, &r) || Self::any_named(&r, x))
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
            let a = args[i];
            let mut r = self.roots(a);
            if let [n] = &walk::root_idents(a)[..]
                && let Some(t) = self.aliases.get(&self.key(n))
            {
                r = self.roots(t);
            }
            for n in &r {
                if roots.iter().any(|x| Self::any_named(x, n) || Self::any_named(n, x)) {
                    return Err((
                        span,
                        format!("two storage arguments of `{}` may name the same storage", f.name),
                    ));
                }
            }
            // A library reaches the caller's storage only through its storage arguments.
            let library = self
                .prog
                .contract(&f.contract)
                .is_some_and(|c| c.kind == ast::ContractKind::Library);
            // The storage the argument names: a state variable by its name, or for a storage
            // parameter or pointer of unknown target (which the callee cannot name, but whose
            // storage it may reach by another name), any state variable.
            let mut names: FxHashSet<String> = FxHashSet::default();
            for n in &r {
                if self.is_state(n) && !self.env.contains_key(&Self::st_key(n)) {
                    names.insert(n.clone());
                } else {
                    names.extend(
                        self.c.state.iter().filter(|s| !s.constant).map(|s| s.name.clone()),
                    );
                }
            }
            if !library
                && !names.is_empty()
                && self.reaches_names(self.fn_stmts(f), &names, &mut FxHashSet::default())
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
            roots.extend(r);
            caps.push(self.index_capture(a)?);
        }
        Ok(caps)
    }

    /// Reports `w` with the function's verdict, once; at `span` when it is about a source.
    fn warn(&mut self, w: String, span: Option<Span>) {
        let w = (w, span);
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// The entry point of this contract that `this.m(args)` runs, when the call is modelled by
    /// running it (see `self_call`): a function of this deployable contract, outside its
    /// constructor (this address holds no code until it returns), a library or a delegated
    /// run, with value-typed parameters and returns (their ABI round trip is the identity), no
    /// call option but `value` (a gas option may starve the callee), not in a `try` (which
    /// also catches a call the EVM fails at its call depth limit, so the catch is reachable
    /// whatever the callee does), and unable to call back into the function being proved.
    /// Among overloads, the one the type checker resolves the callee at `callee` to.
    fn self_call_target(
        &self,
        base: &'a Expr<'a>,
        m: &str,
        args: &[Val],
        opts: Option<&'a ast::NamedArgList<'a>>,
        callee: Span,
        span: Span,
    ) -> Option<&'p Func<'a>> {
        let ExprKind::Ident(b) = &base.peel_parens().kind else { return None };
        if b.name != sym::this
            || !self.env.contains_key("this")
            || self.spec
            || self.in_ctor
            || self.delegate
            || self.in_library()
            || !self.bound.is_empty()
            || self.try_call == Some(span)
            || self.c.kind != ast::ContractKind::Contract
            || opts.is_some_and(|o| o.iter().any(|a| a.name.name != sym::value))
        {
            return None;
        }
        let cands: Vec<&'p Func<'a>> = self
            .c
            .funcs
            .iter()
            .filter(|f| {
                f.name == m
                    && f.is_entry()
                    && !f.item.kind.is_constructor()
                    && f.params.len() == args.len()
            })
            .collect();
        // The overload the type checker resolves the callee to (`same_overload`): with the
        // compiler's names, one function of this contract has its parameter types, or the call
        // is not run here. Without them, the one the argument values select.
        let f = if cands.len() <= 1 {
            cands.first().copied()?
        } else if self.prog.names.is_some() {
            match self.same_overload(&cands, callee)?[..] {
                [f] => f,
                _ => return None,
            }
        } else {
            pick_in(cands, args)?
        };
        let value_ty = |t: &Ty| {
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
        };
        if !f.params.iter().chain(&f.rets).all(|(_, t)| value_ty(t)) || self.reaches_current(f) {
            return None;
        }
        Some(f)
    }

    /// `this.f(args)` sending `value` wei, for the `f` `self_call_target` picked: the call
    /// runs `f` of this contract, with `msg.sender` this contract and `msg.value` the value,
    /// as an internal call of `f` runs it (inlined, or through its contract). The call reverts
    /// where `f` reverts, where `f` is not payable and value is sent, and where this
    /// contract's balance cannot cover the value; the value comes back to this contract, so
    /// the balance is unchanged. Like every call it may still fail for gas or at the EVM's
    /// call depth limit, which a succeeds-if does not count (it assumes enough of both, as it
    /// does for external calls whose interface promises a succeeds-if). None, with nothing
    /// run, when `f` has a contract, whose proof assumed the contract invariants on entry,
    /// and they are not proved here, or when running `f` here is refused (an unsupported
    /// construct in it): the caller then models the call as any external call.
    fn self_call(
        &mut self,
        f: &'p Func<'a>,
        args: &[Val],
        value: Option<&str>,
        span: Span,
    ) -> R<Option<Vec<Val>>> {
        if f.has_contract() && !self.c.invariants.is_empty() {
            let c = self.c;
            let mut ts = vec![];
            for inv in &c.invariants {
                ts.push(self.eval_state_spec(inv.expr)?.t);
            }
            let all = format!("(and true {})", ts.join(" "));
            let guard = self.guard.clone();
            self.smt.role = Some(Role::Advisory);
            if !matches!(self.smt.check(&guard, &all, &[]), Res::Unsat) {
                return Ok(None);
            }
        }
        // A trial run, whose checks are skipped and whose solver state is popped, tells whether
        // `f` runs here at all.
        let snap = self.snapshot();
        self.smt.send("(push 1)\n");
        self.trial += 1;
        let r = self.self_call_run(f, args, value, span);
        self.trial -= 1;
        self.smt.send("(pop 1)\n");
        self.restore(snap);
        if r.is_err() {
            return Ok(None);
        }
        self.self_call_run(f, args, value, span).map(Some)
    }

    fn self_call_run(
        &mut self,
        f: &'p Func<'a>,
        args: &[Val],
        value: Option<&str>,
        span: Span,
    ) -> R<Vec<Val>> {
        let sent = value.unwrap_or("0").to_string();
        if f.item.header.state_mutability() != ast::StateMutability::Payable {
            self.reverts_if(&format!("(not (= {sent} 0))"));
            self.assume(&format!("(= {sent} 0)"));
        } else if let (Some(bal), Some(this)) =
            (self.env.get("__balance").cloned(), self.env.get("this").cloned())
        {
            let held = format!("(select {} {})", bal.t, this.t);
            self.smt.send(&format!("(assert {})\n", Ty::Uint(256).range(&held).unwrap()));
            let enough = format!("(>= {held} {sent})");
            self.reverts_if(&format!("(not {enough})"));
            self.assume(&enough);
        }
        let keys = ["msg.sender", "msg.value", "msg.sig", "msg.data"];
        let saved: Vec<Option<Var>> = keys.iter().map(|k| self.env.get(*k).cloned()).collect();
        let this = self.env["this"].clone();
        self.env.insert("msg.sender".into(), Var { ty: Ty::Addr, t: this.t, len: None });
        self.env.insert("msg.value".into(), Self::val(Ty::Uint(256), sent));
        let sig = self.fresh_var("msg.sig", &Ty::Bytes(32));
        self.env.insert("msg.sig".into(), sig);
        let data = self.fresh_var("msg.data", &Ty::Opaque);
        self.env.insert("msg.data".into(), data);
        let c = self.c;
        // the call runs in a frame of its own: its frame ghosts start arbitrary, and this
        // frame's are as they were once it returns.
        let frame: Vec<(String, Option<Var>)> =
            c.frame_ghosts.iter().map(|g| (g.clone(), self.env.get(g).cloned())).collect();
        for sv in c.state.iter().filter(|s| c.frame_ghosts.contains(&s.name)) {
            let v = self.fresh_var(&sv.name, &sv.ty);
            self.env.insert(sv.name.clone(), v);
        }
        let r = self.internal_call(c, f, args.to_vec(), span, false);
        for (g, v) in frame {
            match v {
                Some(v) => self.env.insert(g, v),
                None => self.env.remove(&g),
            };
        }
        for (k, v) in keys.iter().zip(saved) {
            match v {
                Some(v) => self.env.insert(k.to_string(), v),
                None => self.env.remove(*k),
            };
        }
        r
    }

    /// The state variables of this contract that no entry point but the constructor can write
    /// (see `infer_ctor_fixed`): integers and booleans, and dynamic storage arrays by their
    /// length (`true`). None when the writes of some entry point are not known. Not a variable
    /// whose name another state variable of the hierarchy shares (`Contract::shared`): it is
    /// keyed by its declaration, which an invariant's text cannot name.
    pub(crate) fn ctor_fixed_candidates(&self) -> Vec<(String, bool)> {
        let c = self.c;
        let mut written = BTreeSet::new();
        for f in c.funcs.iter().filter(|f| f.is_entry() && !f.item.kind.is_constructor()) {
            match self.modset(f, &mut FxHashSet::default()) {
                Some(m) => written.extend(m),
                None => return vec![],
            }
        }
        c.state
            .iter()
            .filter(|s| {
                !s.constant
                    && !s.immutable
                    && !s.ghost
                    && !s.transient
                    && !s.name.starts_with("__")
                    && !c.shared.iter().any(|n| n == crate::hir::Names::display(&s.name))
                    && !written.contains(&s.name)
            })
            .filter_map(|s| match &s.ty {
                Ty::Uint(_) | Ty::Int(_) | Ty::Bool => Some((s.name.clone(), false)),
                Ty::Arr(_, None) => Some((s.name.clone(), true)),
                _ => None,
            })
            .collect()
    }

    /// At the normal exit of the constructor being verified: each variable of `ctor_probe` whose
    /// value (or length) is one constant on every path, with the invariant that says so.
    fn probe_ctor_fixed(&mut self) {
        let guard = self.guard.clone();
        for (n, len) in std::mem::take(&mut self.ctor_probe) {
            let Some(v) = self.env.get(&n).cloned() else { continue };
            let t = match (len, &v.len) {
                (false, _) => v.t.clone(),
                (true, Some(l)) => l.clone(),
                (true, None) => continue,
            };
            // one value it takes, then whether it takes no other
            self.smt.role = Some(Role::Advisory);
            let Res::Sat(vals) = self.smt.check(&guard, "false", &[(n.clone(), t.clone())]) else {
                continue;
            };
            let Some((_, c)) = vals.into_iter().next() else { continue };
            let term = match (len, &v.ty) {
                (false, Ty::Bool) if c == "true" || c == "false" => c.clone(),
                _ => match c.parse::<BigInt>() {
                    Ok(k) => num(&k),
                    Err(_) => continue,
                },
            };
            self.smt.role = Some(Role::Advisory);
            if !matches!(self.smt.check(&guard, &format!("(= {t} {term})"), &[]), Res::Unsat) {
                continue;
            }
            let text = if len { format!("{n}.length == {c}") } else { format!("{n} == {c}") };
            self.ctor_fixed.push((n, text));
        }
    }
}

/// Contract invariants the verifier infers, for each contract (by index) with the span of the
/// variable each is about: a state variable that no entry point but the constructor can write
/// keeps, once deployed, the value the constructor left it (other contracts reach this
/// contract's storage only through its entry points, see the trusted base), so where that is one
/// constant on every normal exit of the constructor, `x == c` (or `x.length == c`) holds in
/// every state a transaction starts from. Nothing the solver answered here is trusted: each
/// invariant is then an ordinary contract invariant, established by the constructor and
/// preserved by every entry point through the obligations every invariant has.
pub(crate) fn infer_ctor_fixed(
    prog: &Program<'_>,
    opts: &Opts,
    proved: &FxHashMap<FnKey, bool>,
    mk: &mut dyn FnMut() -> Smt,
) -> Vec<(usize, Vec<(String, Span)>)> {
    let mut out = vec![];
    for (ci, c) in prog.contracts.iter().enumerate() {
        if c.kind != ast::ContractKind::Contract || c.imported {
            continue;
        }
        let Some(ctor) = c.funcs.iter().find(|f| f.name == "constructor") else { continue };
        let mut v = Vc::new(prog, c, mk(), opts);
        v.proved = proved.clone();
        let cands = v.ctor_fixed_candidates();
        if cands.is_empty() {
            continue;
        }
        v.ctor_probe = cands;
        let rep = v.verify_fn(ctor);
        if rep.unsupported.is_some() {
            continue;
        }
        let found: Vec<(String, Span)> = std::mem::take(&mut v.ctor_fixed)
            .into_iter()
            .filter_map(|(n, text)| c.state.iter().find(|s| s.name == n).map(|s| (text, s.span)))
            .collect();
        if !found.is_empty() {
            out.push((ci, found));
        }
    }
    out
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

pub(crate) fn ty_of<'a>(p: &Program<'a>, scope: &[String], t: &'a ast::Type<'a>) -> Ty {
    use ast::{ElementaryType as E, TypeKind as K};
    // A struct the compiler resolves the name to (see `crate::hir`); another kind of type
    // keeps its bare name below, and a name only the compiler can tell apart is refused
    // without its answer.
    let hir = match &t.kind {
        K::Custom(_) => p.hir_struct(t.span),
        _ => None,
    };
    if let Some(Some(k)) = &hir {
        return Ty::Struct(k.clone());
    }
    if let K::Custom(path) = &t.kind
        && p.hir_qualified.contains(path.last().as_str())
        && hir.is_none()
    {
        return Ty::Opaque;
    }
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
        K::Custom(_) if p.type_at(t.span).is_some() => {
            p.type_named_at(t.span).unwrap_or(Ty::Opaque)
        }
        K::Custom(path) if p.qualified_structs.contains(path.last().as_str()) && hir.is_none() => {
            let n = path.last().as_str();
            let segs = path.segments();
            let key = if segs.len() >= 2 {
                p.qualified_struct(segs[segs.len() - 2].as_str(), n)
            } else {
                p.struct_key(scope, n)
            };
            key.map_or(Ty::Opaque, Ty::Struct)
        }
        K::Custom(path) => {
            let n = path.last().as_str();
            let n = if path.segments().len() == 1 {
                p.import_aliases.get(n).map_or(n, String::as_str)
            } else {
                n
            };
            if let Some(k) = p.enums.get(n) {
                Ty::Enum(n.into(), *k)
            } else if p.contract(n).is_some() {
                Ty::Contract(n.into())
            } else if p.struct_fields(n).is_some() {
                Ty::Struct(n.into())
            } else if let Some(u) = p.udvts.get(n) {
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

/// Parameter types as `crate::hir::Names::sig` prints them, without data locations.
fn loose_sig(sig: &str) -> String {
    sig.replace(" memory", "").replace(" calldata", "").replace(" storage", "")
}

/// Puts the arguments `items` of a named call into the callee's parameter order, leaving an
/// unnamed call as it is. `skip` leading parameters (an attached call's receiver) have no
/// argument of their own; `items` includes them in the same positions as `params`.
fn order_named_params<T>(
    params: &[Option<String>],
    args: &ast::CallArgs<'_>,
    skip: usize,
    mut items: Vec<T>,
    name: &str,
    span: Span,
) -> R<Vec<T>> {
    let ast::CallArgsKind::Named(named) = &args.kind else { return Ok(items) };
    let explicit = params.len().saturating_sub(skip);
    if named.len() != explicit || items.len() != params.len() {
        return Err((span, format!("named arguments for `{name}` do not match its parameters")));
    }
    let mut order = Vec::with_capacity(explicit);
    for pn in params.iter().skip(skip) {
        let Some(pn) = pn else {
            return Err((
                span,
                format!("named arguments for `{name}`, which has an unnamed parameter"),
            ));
        };
        let Some(i) = named.iter().position(|a| a.name.as_str() == pn.as_str()) else {
            return Err((
                span,
                format!("named arguments for `{name}` have no argument for parameter `{pn}`"),
            ));
        };
        if order.contains(&i) {
            return Err((span, format!("named arguments for `{name}` repeat parameter `{pn}`")));
        }
        order.push(i);
    }
    let tail: Vec<Option<T>> = items.drain(skip..).map(Some).collect();
    let mut slots = tail;
    for i in order {
        items.push(slots[i].take().expect("validated named argument"));
    }
    Ok(items)
}

fn order_named_call_args<T>(
    params: &[ast::VariableDefinition<'_>],
    args: &ast::CallArgs<'_>,
    skip: usize,
    items: Vec<T>,
    name: &str,
    span: Span,
) -> R<Vec<T>> {
    let names: Vec<Option<String>> =
        params.iter().map(|p| p.name.map(|n| n.as_str().to_string())).collect();
    order_named_params(&names, args, skip, items, name, span)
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
    let scored: Vec<(u32, &'q Func<'a>)> = cands
        .into_iter()
        .filter_map(|f| {
            let mut tot = 0;
            for ((_, p), a) in f.params.iter().zip(args) {
                tot += score(p, &a.ty)?;
            }
            Some((tot, f))
        })
        .collect();
    let best = scored.iter().map(|(t, _)| *t).max()?;
    let mut top = scored.into_iter().filter(|(t, _)| *t == best);
    let first = top.next()?.1;
    // Overloads the erased types cannot tell apart (user-defined value types over one type,
    // `string` and `bytes`): which one runs depends on declared types, which are not kept here.
    if top.next().is_some() {
        return None;
    }
    Some(first)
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

/// A memory parameter, by its function's item address and its name.
type MemKey = (usize, String);

/// Calls a body walk met that pass a memory object to a memory parameter: callee, parameter,
/// and the roots of the argument.
type MemCalls<'p, 'a> = Vec<(&'p Func<'a>, String, Vec<String>)>;

/// How a spec function's body reaches the function itself.
enum Recursion {
    None,
    Direct,
    Mutual,
}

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
            // PUSH1..PUSH32: the immediate must lie within the prefix.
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
fn decide_residuals(rs: &[(usize, Vec<usize>, crate::sexp::Sexp)], ms: u64) -> Vec<Residual> {
    use crate::sexp::Sexp;
    let mut out = vec![Residual::Unknown; rs.len()];
    let mut script = String::from("(set-option :timeout 2000)\n");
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
