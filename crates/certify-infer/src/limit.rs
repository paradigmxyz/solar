//! Where a loop's iteration bound comes from, read off the final EVM IR alone: the part of the
//! control flow one selector's calls reach (`restricted_fuel`), the loop's shape (a guard and a
//! measure of its header stacks) and the limit that bounds the measure on every entry path
//! (`loop_limit`). Together they give the `LoopBound` the loop's resource numbers take.
//!
//! The supported shapes are those of the loops the backend gives a counted loop, each a measure
//! `μ` of the header stack that every iteration lowers:
//!
//! * **down**: the header's first branch tests one header word `w` (nonzero: iterate); every
//!   iteration returns with `w + 1`; `μ = (2^256 - w) % 2^256`;
//! * **up**: the header's first branch is `w_k < w_j`; every iteration returns with `w_k + 1` and
//!   `w_j` unchanged; `μ = w_j - w_k` when `w_k < w_j`, else `0`;
//! * **rotated**: the test ends the body, so the header is the body: every path to the header tests
//!   `w` nonzero, every iteration returns with `w + 1`; `μ` as for down;
//! * **dec**: the header's first branch tests one word `w` (`w`, `iszero w` or `0 < w`); every
//!   iteration returns with `w - 1`; `μ = w`.
//!
//! On every entry path the measure is bounded by one limit: a calldata argument, a storage word of
//! the call's initial state, or literals. Anything else is refused by name. Untrusted: the kernel
//! re-checks every path, so a wrong bound fails a proof and never weakens one.

use crate::{
    asm,
    fuel::{self, Fuel, LoopBound, Unsupported, longest, sccs, successors},
    program::{I, blocks},
    sym::{
        End, Facts, Outcome, Stack, State, W, Word, evaluate, header_word, lit, op, outcomes,
        render,
    },
};
use alloy_primitives::{U256, aliases::U512};
use solar_certify_schema::{
    cert::{FuelOutcome, Limit, LoopFuel},
    stage::evm::Program,
};
use std::{
    collections::{BTreeSet, HashSet},
    fmt,
    rc::Rc,
};

fn unsupported<T>(why: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(why.into()))
}

fn block(blocks: &[Vec<I>], b: usize) -> Result<&[I], Unsupported> {
    blocks
        .get(b)
        .map(Vec::as_slice)
        .ok_or_else(|| Unsupported(format!("a jump to bb{b}, past the last block")))
}

/// The fuel's parts (for one iteration) of the one loop that calls with `facts` reach, over the
/// part of the control flow they reach.
///
/// The entry is explored symbolically from block 0 (a conditional jump the facts decide follows
/// one branch) and stops at the first block inside a cycle of the control flow: that block is the
/// header, and every entry path must stop at the same one. The restricted graph is the entry
/// blocks visited, with the edges the exploration took, and everything the header reaches, with
/// all its edges; the loop is the header's strongly connected component, entered only at the
/// header.
pub fn restricted_fuel(program: &Program, facts: &Facts) -> Result<Fuel, Unsupported> {
    restricted_fuel_of(&blocks(program), facts)
}

fn restricted_fuel_of(blocks: &[Vec<I>], facts: &Facts) -> Result<Fuel, Unsupported> {
    let succ = successors(blocks)?;
    let comps = sccs(&succ);
    let mut cyclic = BTreeSet::new();
    for c in &comps {
        if c.len() > 1 || c.iter().any(|&v| succ[v].contains(&v)) {
            cyclic.extend(c.iter().copied());
        }
    }
    if cyclic.contains(&0) {
        return unsupported("the program's entry block is inside a loop");
    }
    struct Explore<'a> {
        blocks: &'a [Vec<I>],
        facts: &'a Facts,
        cyclic: &'a BTreeSet<usize>,
        entry: BTreeSet<usize>,
        edges: BTreeSet<(usize, usize)>,
        heads: BTreeSet<usize>,
        seen: HashSet<(usize, Stack)>,
    }
    impl Explore<'_> {
        /// Depth first from block 0, each block's paths in order, without recursion: an entry
        /// path may be as long as the program.
        fn go(&mut self) -> Result<(), Unsupported> {
            let mut todo = vec![(0, Stack::new(), 0)];
            while let Some((b, st, depth)) = todo.pop() {
                if !self.seen.insert((b, st.clone())) {
                    continue;
                }
                if depth > self.blocks.len() {
                    return unsupported(
                        "an entry path of the restricted calls does not reach a loop",
                    );
                }
                self.entry.insert(b);
                let mut next = Vec::new();
                for o in outcomes(block(self.blocks, b)?, &st, State::At(depth), self.facts)? {
                    let End::Goto(t, nst) = o.end else { continue };
                    self.edges.insert((b, t));
                    if self.cyclic.contains(&t) {
                        self.heads.insert(t);
                    } else {
                        next.push((t, nst, depth + 1));
                    }
                }
                todo.extend(next.into_iter().rev());
            }
            Ok(())
        }
    }
    let mut ex = Explore {
        blocks,
        facts,
        cyclic: &cyclic,
        entry: BTreeSet::new(),
        edges: BTreeSet::new(),
        heads: BTreeSet::new(),
        seen: HashSet::new(),
    };
    ex.go()?;
    if ex.heads.len() != 1 {
        return unsupported(format!(
            "calls of selector 0x{:x} reach {} loop headers; the restriction takes exactly one",
            facts.sel.unwrap_or_default(),
            ex.heads.len()
        ));
    }
    let h = *ex.heads.first().expect("one header");
    let comp = comps.iter().find(|c| c.contains(&h)).expect("the header's component");
    let (mut reach, mut todo) = (BTreeSet::from([h]), vec![h]);
    while let Some(u) = todo.pop() {
        for &w in &succ[u] {
            if reach.insert(w) {
                todo.push(w);
            }
        }
    }
    let mut rsucc: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); succ.len()];
    for &u in &reach {
        rsucc[u].extend(succ[u].iter().copied());
    }
    for &(u, w) in &ex.edges {
        rsucc[u].insert(w);
    }
    let nodes: BTreeSet<usize> = ex.entry.union(&reach).copied().collect();
    if nodes
        .iter()
        .filter(|u| !comp.contains(u))
        .any(|&u| rsucc[u].iter().any(|w| comp.contains(w) && *w != h))
    {
        return unsupported("the restricted loop has more than one entry block");
    }
    let inner: Vec<Vec<usize>> = rsucc
        .iter()
        .enumerate()
        .map(|(u, ws)| ws.iter().copied().filter(|&w| !(w == h && comp.contains(&u))).collect())
        .collect();
    let one = U512::from(1u8);
    let body = longest(&inner, h, |_| one, Some(comp))?;
    let mut b = U512::ZERO;
    for &u in comp.iter().filter(|&&u| succ[u].contains(&h)) {
        let Some(&len) = body.get(&u) else {
            return unsupported(format!("the latch bb{u} is not reached from the header"));
        };
        b = b.max(len);
    }
    let total = longest(&inner, 0, |v| one + if v == h { b } else { U512::ZERO }, None)?;
    let total = total.values().copied().max().unwrap_or_default();
    let x = longest(&inner, h, |_| one, None)?.values().copied().max().unwrap_or_default();
    let e = total - b - x;
    Ok(Fuel {
        header: h,
        body: b.to::<u64>(),
        exit: x.to::<u64>(),
        entry: e.to::<u64>(),
        fuel: total,
    })
}

/// The kind of a loop's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// A word that steps up to zero, tested first.
    Down,
    /// A word that steps up below another, tested first.
    Up,
    /// A word that steps up to zero, tested at the end of the body.
    Rotated,
    /// A word that steps down to zero, tested first.
    Dec,
}

/// A guard and a measure of header stacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Its kind.
    pub kind: ShapeKind,
    /// The counter word's depth in the header stack.
    pub k: usize,
    /// The limit word's depth, for `up`.
    pub j: Option<usize>,
    /// The header's first decision, when the shape cases on it.
    first: Option<W>,
    /// Whether that jump is taken when the loop iterates.
    taken: bool,
    /// For `dec`, whether the test is `0 < w` rather than `w` or `iszero w`.
    positive: bool,
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            ShapeKind::Down => "down",
            ShapeKind::Up => "up",
            ShapeKind::Rotated => "rotated",
            ShapeKind::Dec => "dec",
        };
        match self.j {
            Some(j) => write!(f, "{kind}(k={}, j={j})", self.k),
            None => write!(f, "{kind}(k={}, j=None)", self.k),
        }
    }
}

impl Shape {
    fn new(kind: ShapeKind, k: usize, first: Option<W>) -> Self {
        Self { kind, k, j: None, first, taken: true, positive: false }
    }

    /// That the path's decisions `hyps` give the guard at the header stack `nst`.
    fn guard(&self, nst: &Stack, hyps: &[(W, bool)]) -> Result<(), Unsupported> {
        if self.kind != ShapeKind::Rotated
            || hyps.iter().any(|(c, t)| nonzero_by(c, *t, &nst[self.k]))
        {
            return Ok(());
        }
        unsupported("a rotated loop reaches its header without testing its counter word nonzero")
    }

    /// That an iteration returning with the header stack `nst` lowers the measure.
    fn step(&self, nst: &Stack, n: usize) -> Result<(), Unsupported> {
        if nst.len() != n {
            return unsupported("an iteration returns to the header with another stack depth");
        }
        let w = header_word(self.k);
        let one = lit(U256::from(1));
        let steps = match self.kind {
            ShapeKind::Up => {
                let j = self.j.expect("up has a limit word");
                if *nst[j] != Word::Var(j) {
                    return unsupported("an iteration changes the loop's limit word");
                }
                vec![op("add", vec![one.clone(), w.clone()])?, op("add", vec![w, one])?]
            }
            ShapeKind::Dec => {
                let ones = lit(U256::MAX);
                let steps = [
                    op("sub", vec![w.clone(), one])?,
                    op("add", vec![w.clone(), ones.clone()])?,
                    op("add", vec![ones, w])?,
                ];
                if !steps.contains(&nst[self.k]) {
                    return unsupported(
                        "an iteration returns to the header without stepping the counter down by one",
                    );
                }
                steps.to_vec()
            }
            ShapeKind::Down | ShapeKind::Rotated => {
                vec![op("add", vec![one.clone(), w.clone()])?, op("add", vec![w, one])?]
            }
        };
        if !steps.contains(&nst[self.k]) {
            return unsupported(
                "an iteration returns to the header without stepping the counter by one",
            );
        }
        Ok(())
    }
}

/// Whether a decision proves the word `w` nonzero: a jump on `w` taken, or on `w = 0` not
/// taken.
fn nonzero_by(c: &W, taken: bool, w: &W) -> bool {
    (c == w && taken) || (!taken && matches!(&**c, Word::Op("iszero", a) if a[0] == *w))
}

fn var(w: &Word) -> Option<usize> {
    if let Word::Var(k) = *w { Some(k) } else { None }
}

/// A header test of one word for the dec shape: its depth, whether the jump is taken when the
/// loop iterates, and whether it tests `0 < w`.
fn dec_test(c: &Word) -> Option<(usize, bool, bool)> {
    let zero = Word::Lit(U256::ZERO);
    match c {
        Word::Var(k) => Some((*k, true, false)),
        Word::Op("iszero", a) => Some((var(&a[0])?, false, false)),
        Word::Op("gt", a) if *a[1] == zero => Some((var(&a[0])?, true, true)),
        Word::Op("lt", a) if *a[0] == zero => Some((var(&a[1])?, true, true)),
        _ => None,
    }
}

/// The shapes to try, in order, from the header's paths at symbolic stack words.
fn shapes_of(houts: &[Outcome], n: usize) -> Vec<Shape> {
    let mut out = Vec::new();
    let firsts: HashSet<&W> = houts
        .iter()
        .filter_map(|o| o.jumpis.first())
        .filter(|j| !j.decided)
        .map(|j| &j.word)
        .collect();
    let c0 = houts.first().and_then(|o| o.jumpis.first()).map(|j| j.word.clone());
    if let (1, Some(c0)) = (firsts.len(), c0) {
        if let Word::Var(k) = *c0 {
            out.push(Shape::new(ShapeKind::Down, k, Some(c0.clone())));
        }
        if let Some((k, taken, positive)) = dec_test(&c0) {
            out.push(Shape { taken, positive, ..Shape::new(ShapeKind::Dec, k, Some(c0.clone())) });
        }
        let cmp = match &*c0 {
            Word::Op("lt", a) => Some((&a[0], &a[1])),
            Word::Op("gt", a) => Some((&a[1], &a[0])),
            _ => None,
        };
        if let Some((Some(k), Some(j))) = cmp.map(|(a, b)| (var(a), var(b))) {
            out.push(Shape { j: Some(j), ..Shape::new(ShapeKind::Up, k, Some(c0.clone())) });
        }
    }
    out.extend((0..n).map(|k| Shape::new(ShapeKind::Rotated, k, None)));
    out
}

/// What bounds the measure of an entry's header stack.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryBound {
    /// The calldata argument with this index.
    Arg(u32),
    /// The initial state's storage word at this slot.
    Slot(U256),
    /// A measure the words fix.
    Const(U256),
}

impl EntryBound {
    /// The bound's kind: `arg`, `slot` or `const`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Arg(_) => "arg",
            Self::Slot(_) => "slot",
            Self::Const(_) => "const",
        }
    }
}

/// The limit word `e` bounds a measure by: a calldata argument below `nargs`, or a storage slot
/// of the call's initial state.
pub fn limit_of(e: &Word, nargs: u32) -> Option<EntryBound> {
    match e {
        Word::Cdw(off) => {
            let Word::Lit(off) = **off else { return None };
            let arg = off.checked_sub(U256::from(4))?;
            (arg % U256::from(32) == U256::ZERO && arg / U256::from(32) < U256::from(nargs))
                .then(|| EntryBound::Arg((arg / U256::from(32)).to::<u32>()))
        }
        Word::Sload(State::Initial, slot) => match **slot {
            Word::Lit(slot) => Some(EntryBound::Slot(slot)),
            _ => None,
        },
        _ => None,
    }
}

/// How the measure of the entry's header stack `nst` is bounded.
pub fn entry_bound(shape: &Shape, nst: &Stack, nargs: u32) -> Result<EntryBound, Unsupported> {
    let none = Facts::default();
    let k = &nst[shape.k];
    match shape.kind {
        ShapeKind::Up => {
            let j = &nst[shape.j.expect("up has a limit word")];
            if let (Some(vi), Some(vn)) = (evaluate(k, &none), evaluate(j, &none)) {
                return Ok(EntryBound::Const(vn.saturating_sub(vi)));
            }
            limit_of(j, nargs).ok_or_else(|| {
                Unsupported(format!(
                    "the loop's limit enters the header as {}, not a call argument, an initial \
                     storage word or a literal",
                    render(j)
                ))
            })
        }
        ShapeKind::Dec => {
            if let Some(v) = evaluate(k, &none) {
                return Ok(EntryBound::Const(v));
            }
            limit_of(k, nargs).ok_or_else(|| {
                Unsupported(format!(
                    "the loop's counter word enters the header as {}, not a call argument, an \
                     initial storage word or a literal",
                    render(k)
                ))
            })
        }
        ShapeKind::Down | ShapeKind::Rotated => {
            if let Some(v) = evaluate(k, &none) {
                return Ok(EntryBound::Const(v.wrapping_neg()));
            }
            if let Word::Op("sub", a) = &**k
                && *a[0] == Word::Lit(U256::ZERO)
                && let Some(lim) = limit_of(&a[1], nargs)
            {
                return Ok(lim);
            }
            unsupported(format!(
                "the loop's counter word enters the header as {}, not 0 - a call argument, an \
                 initial storage word or a literal",
                render(k)
            ))
        }
    }
}

/// Where a walk's path ends: at the header, with its stack, or at a block that halts.
enum Leaf<'a> {
    Header(&'a Stack),
    End,
}

/// The walks over the paths from a block to the header or an end, in the order the proof takes
/// them, each leaf with its depth and the path's free decisions.
struct Walk<'a> {
    blocks: &'a [Vec<I>],
    header: usize,
    facts: Facts,
    states: usize,
    /// The depth past which a path is refused: no leaf is that deep in a program whose only
    /// cycles pass through the header.
    limit: usize,
}

type LeafFn<'f> = dyn FnMut(Leaf<'_>, usize, &[(W, bool)]) -> Result<(), Unsupported> + 'f;

/// The decisions on a path so far, shared by the paths that branch from it.
type Hyps = Rc<[(W, bool)]>;

/// What a walk has left to do, the next step last.
enum Task {
    /// The paths through block `b`, entered with `stack` in `state` at `depth`.
    Block {
        b: usize,
        stack: Stack,
        state: State,
        depth: usize,
        forced: Option<(W, bool)>,
        acc: Hyps,
    },
    /// The paths of one block's `outs` that start with the free decisions `prefix`.
    Split {
        outs: Rc<[Outcome]>,
        prefix: Vec<bool>,
        depth: usize,
        forced: Option<(W, bool)>,
        acc: Hyps,
    },
}

impl Walk<'_> {
    /// Every path from block `b`, depth first: a block's paths split at their free decisions in
    /// order, the decision's positive branch first unless `forced` (the header's first decision)
    /// fixes it; a path that ends at the header or halts is a leaf, and one that jumps elsewhere
    /// continues in that block. Without recursion: a path may be as long as the program, and a
    /// block may decide as often as it has instructions.
    fn walk(
        &mut self,
        b: usize,
        stack: &Stack,
        state: State,
        forced: Option<(W, bool)>,
        leaf: &mut LeafFn<'_>,
    ) -> Result<(), Unsupported> {
        let acc = Hyps::from(Vec::new());
        let mut todo = vec![Task::Block { b, stack: stack.clone(), state, depth: 0, forced, acc }];
        while let Some(task) = todo.pop() {
            match task {
                Task::Block { b, stack, state, depth, forced, acc } => {
                    if depth > self.limit {
                        // NOTE: only a cycle that misses the header gets here.
                        return unsupported(
                            "a path neither halts nor returns to the loop's header",
                        );
                    }
                    let outs = outcomes(block(self.blocks, b)?, &stack, state, &self.facts)?;
                    todo.push(Task::Split {
                        outs: outs.into(),
                        prefix: Vec::new(),
                        depth,
                        forced,
                        acc,
                    });
                }
                Task::Split { outs, mut prefix, depth, forced, acc } => {
                    let mut here = outs.iter().filter(|o| o.choices.starts_with(&prefix));
                    let Some(o) = here
                        .clone()
                        .find(|o| o.choices.len() == prefix.len())
                        .or_else(|| here.next())
                    else {
                        return unsupported("a decision without a path");
                    };
                    if o.choices.len() == prefix.len() {
                        let mut hyps = acc.to_vec();
                        hyps.extend(
                            o.jumpis
                                .iter()
                                .filter(|j| !j.decided)
                                .map(|j| (j.word.clone(), j.taken)),
                        );
                        match &o.end {
                            End::Halt => leaf(Leaf::End, depth, &hyps)?,
                            End::Goto(nb, nst) if *nb == self.header => {
                                leaf(Leaf::Header(nst), depth + 1, &hyps)?
                            }
                            End::Goto(nb, nst) => {
                                self.states += 1;
                                todo.push(Task::Block {
                                    b: *nb,
                                    stack: nst.clone(),
                                    state: State::At(self.states),
                                    depth: depth + 1,
                                    forced: None,
                                    acc: hyps.into(),
                                });
                            }
                        }
                        continue;
                    }
                    let c = o.jumpis.iter().filter(|j| !j.decided).nth(prefix.len());
                    let c = c.expect("a free decision").word.clone();
                    if let Some((f, taken)) = &forced
                        && *f == c
                    {
                        prefix.push(*taken);
                        todo.push(Task::Split { outs, prefix, depth, forced: None, acc });
                        continue;
                    }
                    let pos = matches!(&*c, Word::Op("lt" | "gt" | "eq" | "iszero", _));
                    // The positive branch is pushed last, so it is walked first.
                    for branch in [!pos, pos] {
                        let mut prefix = prefix.clone();
                        prefix.push(branch);
                        let (outs, forced, acc) = (outs.clone(), forced.clone(), acc.clone());
                        todo.push(Task::Split { outs, prefix, depth, forced, acc });
                    }
                }
            }
        }
        Ok(())
    }
}

/// The limit of the one loop that calls of `selector` with `nargs` word arguments reach, with
/// `fuel`'s header, `B`, `X` and `E` (of `restricted_fuel`, or of the whole program's one
/// loop).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopLimit {
    /// The shape whose every path closes, the first that does.
    pub shape: Shape,
    /// What bounds the measure on every entry path: one argument or slot, or literals (the
    /// highest of their measures).
    pub bound: EntryBound,
}

impl LoopLimit {
    /// Where the limit is read, as the resource numbers record it.
    pub fn limit(&self) -> Limit {
        match &self.bound {
            EntryBound::Arg(m) => Limit::Arg(*m),
            EntryBound::Slot(n) => Limit::Slot((*n).into()),
            EntryBound::Const(m) => Limit::Literal((*m).into()),
        }
    }

    /// `M`: the iterations of every call, the literal measure or the range of a word.
    pub fn iterations(&self) -> U256 {
        match self.bound {
            EntryBound::Const(m) => m,
            EntryBound::Arg(_) | EntryBound::Slot(_) => U256::MAX,
        }
    }
}

/// The shape and the limit of the loop at `fuel`'s header for calls of `selector` with `nargs`
/// word arguments. The shapes are tried in order; the first whose every iteration, exit and entry
/// path closes is the loop's, and when none does every refusal is named.
pub fn loop_limit(
    program: &Program,
    fuel: &Fuel,
    selector: u32,
    nargs: u32,
) -> Result<LoopLimit, Unsupported> {
    loop_limit_of(&blocks(program), fuel, selector, nargs)
}

fn loop_limit_of(
    blocks: &[Vec<I>],
    fuel: &Fuel,
    selector: u32,
    nargs: u32,
) -> Result<LoopLimit, Unsupported> {
    let (h, b, x, e) = (fuel.header, fuel.body as usize, fuel.exit as usize, fuel.entry as usize);
    if x < 1 {
        return unsupported("the exit takes no block");
    }
    let facts = Facts::call(selector, nargs);
    // The header's depth from every entry path, depth first and in the order of each block's
    // paths, without recursion: an entry path may be as long as the program.
    fn scan(
        blocks: &[Vec<I>],
        (h, e, facts): (usize, usize, &Facts),
        arrivals: &mut Vec<usize>,
    ) -> Result<(), Unsupported> {
        enum Step {
            Block(usize, Stack, usize),
            Arrive(usize),
        }
        let mut todo = vec![Step::Block(0, Stack::new(), 0)];
        while let Some(step) = todo.pop() {
            let (b, st, depth) = match step {
                Step::Arrive(n) => {
                    arrivals.push(n);
                    continue;
                }
                Step::Block(b, st, depth) => (b, st, depth),
            };
            if depth > e {
                return unsupported(format!("an entry path is longer than E = {e} blocks"));
            }
            let mut next = Vec::new();
            for o in outcomes(block(blocks, b)?, &st, State::At(depth), facts)? {
                match o.end {
                    End::Halt => {}
                    End::Goto(t, nst) if t == h => next.push(Step::Arrive(nst.len())),
                    End::Goto(t, nst) => next.push(Step::Block(t, nst, depth + 1)),
                }
            }
            todo.extend(next.into_iter().rev());
        }
        Ok(())
    }
    let mut arrivals = Vec::new();
    scan(blocks, (h, e, &facts), &mut arrivals)?;
    let n = arrivals.first().copied().unwrap_or_default();
    if arrivals.is_empty() || arrivals.iter().any(|&d| d != n) {
        return unsupported("the header is entered with stacks of different depths");
    }
    let ws: Stack = (0..n).map(header_word).collect();
    let houts = outcomes(block(blocks, h)?, &ws, State::At(0), &Facts::default())?;
    let mut reasons = Vec::new();
    for shape in shapes_of(&houts, n) {
        let walk = Walk {
            blocks,
            header: h,
            facts: Facts::default(),
            states: 0,
            limit: b.max(x).max(e) + blocks.len(),
        };
        match closes(walk, &shape, &ws, (n, b, x, e), &facts, nargs) {
            Ok(bound) => return Ok(LoopLimit { shape, bound }),
            Err(why) => reasons.push(format!("{shape}: {why}")),
        }
    }
    unsupported(format!("no loop shape closes: {}", reasons.join("; ")))
}

/// The bound of the measure on the entry paths, when every path of `shape` closes.
fn closes(
    mut walk: Walk<'_>,
    shape: &Shape,
    ws: &Stack,
    (n, b, x, e): (usize, usize, usize, usize),
    facts: &Facts,
    nargs: u32,
) -> Result<EntryBound, Unsupported> {
    let h = walk.header;
    // Iteration: from the header with the guard and a nonzero measure, within B blocks the header
    // again with the guard and a lower measure, or a block that halts.
    let forced = shape.first.clone().map(|f| (f, shape.taken));
    walk.walk(h, ws, State::At(0), forced, &mut |leaf, depth, hyps| {
        if depth > b {
            return unsupported("an iteration takes more than B blocks");
        }
        match leaf {
            Leaf::End => Ok(()),
            Leaf::Header(nst) => {
                shape.step(nst, n)?;
                shape.guard(nst, hyps)
            }
        }
    })?;
    // Exit: from the header with the guard and measure zero, a block that halts within X blocks.
    if shape.kind != ShapeKind::Rotated {
        let forced = shape.first.clone().map(|f| (f, !shape.taken));
        walk.walk(h, ws, State::At(0), forced, &mut |leaf, depth, _| match leaf {
            Leaf::Header(_) => unsupported("the loop's exit returns to its header"),
            Leaf::End if depth + 1 > x => {
                unsupported(format!("the exit takes more than X = {x} blocks"))
            }
            Leaf::End => Ok(()),
        })?;
    }
    // Entry: from the program's entry, within E blocks the header with the guard at a measure of
    // at most M, or a block that halts.
    let mut bounds = Vec::new();
    walk.facts = *facts;
    walk.walk(0, &Stack::new(), State::Initial, None, &mut |leaf, depth, hyps| {
        if depth > e {
            return unsupported("an entry path takes more than E blocks");
        }
        let Leaf::Header(nst) = leaf else { return Ok(()) };
        if nst.len() != n {
            return unsupported("the header is entered with stacks of different depths");
        }
        bounds.push(entry_bound(shape, nst, nargs)?);
        shape.guard(nst, hyps)
    })?;
    let kinds: BTreeSet<&str> = bounds.iter().map(EntryBound::kind).collect();
    if kinds.len() != 1 {
        let kinds: Vec<_> = kinds.iter().map(|k| format!("'{k}'")).collect();
        return unsupported(format!(
            "the loop's limit is not of one kind on every entry path: [{}]",
            kinds.join(", ")
        ));
    }
    if let Some(m) = bounds
        .iter()
        .filter_map(|b| if let EntryBound::Const(m) = b { Some(*m) } else { None })
        .max()
    {
        return Ok(EntryBound::Const(m));
    }
    let found: BTreeSet<&EntryBound> = bounds.iter().collect();
    if found.len() != 1 {
        let (kind, values): (_, Vec<_>) = (
            bounds[0].kind(),
            found
                .iter()
                .map(|b| match b {
                    EntryBound::Arg(m) => m.to_string(),
                    EntryBound::Slot(n) | EntryBound::Const(n) => n.to_string(),
                })
                .collect(),
        );
        return unsupported(format!(
            "the loop's limit is not one {kind} on every entry path: [{}]",
            values.join(", ")
        ));
    }
    Ok(bounds.swap_remove(0))
}

/// The `loop_fuel` document of the one loop that calls of `selector` with `nargs` word arguments
/// reach in the final EVM IR `stage` of `function`, with its bound read off the final EVM IR:
/// `restricted_fuel`'s parts, `loop_limit`'s limit, and the numbers at that limit.
pub fn call_loop_fuel(
    stage: &str,
    program: &Program,
    code: &[u8],
    function: &str,
    selector: u32,
    nargs: u32,
) -> LoopFuel {
    let numbers = || {
        if let Some((b, i)) = asm::outside(program, false) {
            return unsupported(format!(
                "the final EVM IR is outside the loop checker's fragment: block {b}: {i}"
            ));
        }
        let blocks = blocks(program);
        let f = restricted_fuel_of(&blocks, &Facts::call(selector, nargs))?;
        let limit = loop_limit_of(&blocks, &f, selector, nargs)?;
        let m = limit.iterations();
        let bound = LoopBound {
            function: function.to_string(),
            selector: Some(selector),
            limit: limit.limit(),
            iterations: m,
        };
        fuel::numbers(program, code, &f.with_iterations(m), &bound)
    };
    let outcome = match numbers() {
        Ok(n) => fuel::outcome_of(n),
        Err(Unsupported(why)) => FuelOutcome::Unsupported { why },
    };
    LoopFuel {
        function: function.to_string(),
        selector: Some(selector),
        final_evm_ir: stage.to_string(),
        outcome,
    }
}
