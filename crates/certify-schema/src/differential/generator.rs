//! The differential harness's generator and its reader of Lean's records, shared by the harness
//! (`tools/certify/diff`, which includes this file) and the report's reader
//! ([`super::Report::validate`]), so the reader regenerates what the harness generates instead of
//! restating it.
//!
//! - The constructor's trial argument lists ([`trials`]) and every call the harness makes
//!   ([`schedule`]) follow from the seed, the parameters and the storage each deployment left,
//!   through one deterministic generator ([`Rng`], [`arg_lists`]). The number of random argument
//!   lists and of sequences are constants ([`RANDOM`], [`SEQUENCES`]), so a report's seed fixes
//!   them all.
//! - Lean's records (`DEPLOY`, `DEPLOYW`, `R` and `END`) are read by [`parse_records`].
//! - What the reader regenerates of one check is bounded by [`admit`], which the harness checks its
//!   own check against before making a call, so the two admit the same checks.
//!
//! It depends only on `U256`, which the including module provides.

use super::U256;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// The caller's address.
pub(crate) const CALLER: u64 = 0x2000;
/// The callee's address.
pub(crate) const SELF: u64 = 0x1000;
/// The random argument lists of each function's single calls.
pub(crate) const RANDOM: usize = 6;
/// The sequences run after the single calls.
pub(crate) const SEQUENCES: usize = 4;
/// The calls of each sequence.
pub(crate) const SEQUENCE_CALLS: usize = 6;
/// The constructor argument lists a check deploys with: the generator's first three.
pub(crate) const CONSTRUCTOR_TRIALS: usize = 3;
/// The value of a payable function's extra call.
pub(crate) const PAYABLE_VALUE: u64 = 1000;
/// The most parameter words the generator builds a function's or a constructor's calls of: each
/// word adds about eight argument lists, each called from four starting storages.
pub(crate) const MAX_WORDS: usize = 32;
/// The most calls the generator makes in one check.
pub(crate) const MAX_CALLS: usize = 1 << 16;
/// The calls of each sequence, all sequences together.
pub(crate) const SEQUENCE_CALLS_IN_ALL: usize = SEQUENCES * SEQUENCE_CALLS;
/// The most steps the reader takes to regenerate one check ([`admit`]).
pub(crate) const MAX_WORK: u64 = 1 << 20;
/// The random argument lists the constructor's trials are drawn from.
const CONSTRUCTOR_RANDOM: usize = 1;
/// The random argument lists a sequence call is drawn from.
const SEQUENCE_RANDOM: usize = 2;
/// The increment of [`Rng`]'s state per draw.
const GOLDEN: u64 = 0x9e3779b97f4a7c15;
/// The deepest nesting of arrays and tuples the generator reads in a type.
const MAX_DEPTH: usize = 8;

/// A word-sized parameter type the generator knows the clean range of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scalar {
    Uint(u32),
    Int(u32),
    Address,
    Bool,
    FixedBytes(u32),
}

/// One parameter as the generator builds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Param {
    /// One head word (a static array or struct is flattened into these).
    Word(Scalar),
    /// A dynamic array of words.
    Array(Scalar),
    /// `bytes` or `string`.
    Bytes,
}

/// One argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Arg {
    W(U256),
    A(Vec<U256>),
    B(Vec<u8>),
}

/// A small deterministic generator (splitmix64), so a run is reproducible from its seed.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GOLDEN);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    pub(crate) fn word(&mut self) -> U256 {
        U256::from_limbs([self.next(), self.next(), self.next(), self.next()])
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    /// Skips `n` draws: the state after them depends on nothing else.
    pub(crate) fn skip(&mut self, n: u64) {
        self.0 = self.0.wrapping_add(n.wrapping_mul(GOLDEN));
    }

    /// The draws made since the state was `start`.
    pub(crate) fn draws_since(&self, start: u64) -> u64 {
        // GOLDEN is odd, so it has an inverse modulo 2^64 (Newton's iteration doubles the
        // correct low bits each step).
        let mut inverse = GOLDEN;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(GOLDEN.wrapping_mul(inverse)));
        }
        self.0.wrapping_sub(start).wrapping_mul(inverse)
    }
}

/// Every word type solc's ABI can give a parameter.
pub(crate) fn scalars() -> Vec<Scalar> {
    let mut out = vec![];
    for n in (8..=256).step_by(8) {
        out.push(Scalar::Uint(n));
        out.push(Scalar::Int(n));
    }
    out.push(Scalar::Address);
    out.push(Scalar::Bool);
    out.extend((1..=32).map(Scalar::FixedBytes));
    out
}

/// A decimal numeral as a canonical type writes one: digits without a leading zero.
fn numeral(n: &str) -> Option<usize> {
    let canonical =
        (1..=19).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()) && !n.starts_with('0');
    if canonical { n.parse().ok() } else { None }
}

/// The word type `ty` names: `uintN` and `intN` for N a multiple of 8 from 8 to 256 (256
/// without N), `address`, `bool`, and `bytesN` for N from 1 to 32.
fn scalar(ty: &str) -> Option<Scalar> {
    let width = |n: &str| if n.is_empty() { Some(256) } else { numeral(n) };
    let integer = |n: &usize| (8..=256).contains(n) && n % 8 == 0;
    if let Some(n) = ty.strip_prefix("uint") {
        return width(n).filter(integer).map(|n| Scalar::Uint(n as u32));
    }
    if let Some(n) = ty.strip_prefix("int") {
        return width(n).filter(integer).map(|n| Scalar::Int(n as u32));
    }
    match ty {
        "address" => return Some(Scalar::Address),
        "bool" => return Some(Scalar::Bool),
        _ => {}
    }
    let n = numeral(ty.strip_prefix("bytes")?)?;
    (1..=32).contains(&n).then_some(Scalar::FixedBytes(n as u32))
}

/// The comma-separated types of a canonical type list, split outside parentheses.
fn split_types(list: &str) -> Vec<&str> {
    if list.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    let (mut depth, mut start) = (0usize, 0);
    for (i, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

/// The static words of a canonical type (a static array or tuple of words flattened), nested at
/// most [`MAX_DEPTH`] deep below `depth`, refused past [`MAX_WORDS`] words before they are built.
fn words(ty: &str, depth: usize) -> Result<Vec<Scalar>, String> {
    if depth > MAX_DEPTH {
        return Err(format!("{ty} nests arrays and tuples deeper than {MAX_DEPTH}"));
    }
    let too_many = || format!("{ty} has more than {MAX_WORDS} words");
    if ty.ends_with(']')
        && let Some(open) = ty.rfind('[')
    {
        let inner = &ty[..open];
        let len = &ty[open + 1..ty.len() - 1];
        if len.is_empty() {
            return Err(format!("dynamic array {ty} inside a static type"));
        }
        let n = numeral(len).ok_or_else(|| format!("array length {len:?} in {ty}"))?;
        let w = words(inner, depth + 1)?;
        if n.checked_mul(w.len()).is_none_or(|total| total > MAX_WORDS) {
            return Err(too_many());
        }
        return Ok((0..n).flat_map(|_| w.clone()).collect());
    }
    if let Some(list) = ty.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        if list.is_empty() {
            return Err(format!("empty tuple {ty}"));
        }
        let mut out = vec![];
        for c in split_types(list) {
            out.extend(words(c, depth + 1)?);
            if out.len() > MAX_WORDS {
                return Err(too_many());
            }
        }
        return Ok(out);
    }
    scalar(ty).map(|s| vec![s]).ok_or_else(|| format!("unsupported type {ty}"))
}

/// The parameters the generator builds for one parameter of canonical type `ty` (the type as a
/// function's signature writes it, a tuple as its parenthesized components), or why it cannot.
fn params(ty: &str) -> Result<Vec<Param>, String> {
    if ty == "bytes" || ty == "string" {
        return Ok(vec![Param::Bytes]);
    }
    if let Some(inner) = ty.strip_suffix("[]") {
        return scalar(inner)
            .map(|s| vec![Param::Array(s)])
            .ok_or_else(|| format!("dynamic array of {inner}"));
    }
    Ok(words(ty, 0)?.into_iter().map(Param::Word).collect())
}

/// The parameters the generator builds for parameters of the canonical types `types`, or why it
/// cannot: the first it cannot build, or more than [`MAX_WORDS`] in all.
pub(crate) fn list_params<'a>(
    types: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<Param>, String> {
    let mut out = vec![];
    for ty in types {
        out.extend(params(ty)?);
        if out.len() > MAX_WORDS {
            return Err(format!("more than {MAX_WORDS} parameter words"));
        }
    }
    Ok(out)
}

/// The parameters of a function from its canonical signature `name(type,...)`, or why the
/// generator cannot build its calls (the first parameter it cannot build).
pub(crate) fn signature_params(signature: &str) -> Result<Vec<Param>, String> {
    let list = signature
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .ok_or_else(|| format!("{signature} is not a signature"))?;
    list_params(split_types(list))
}

fn mask(bits: u32) -> U256 {
    if bits >= 256 { U256::MAX } else { (U256::from(1) << bits as usize) - U256::from(1) }
}

/// The clean values worth trying for a word, then random clean ones.
fn clean(s: &Scalar, rng: &mut Rng) -> Vec<U256> {
    match s {
        Scalar::Uint(n) => {
            let m = mask(*n);
            vec![
                U256::ZERO,
                U256::from(1),
                U256::from(2),
                m,
                m >> 1usize,
                rng.word() & m,
                U256::from(rng.below(1000)),
            ]
        }
        Scalar::Int(n) => {
            // Two's complement words of -1, min, max, small positives and negatives.
            let m = mask(*n);
            let min = U256::from(1) << (*n as usize - 1);
            let sext = |v: U256| if v & min != U256::ZERO { v | !m } else { v };
            vec![
                U256::ZERO,
                U256::from(1),
                U256::MAX,
                sext(min),
                m >> 1usize,
                sext(rng.word() & m),
                U256::MAX - U256::from(rng.below(1000)),
            ]
        }
        Scalar::Address => {
            vec![U256::ZERO, U256::from(CALLER), U256::from(SELF), rng.word() & mask(160)]
        }
        Scalar::Bool => vec![U256::ZERO, U256::from(1)],
        Scalar::FixedBytes(n) => {
            let keep = !mask(256 - 8 * n);
            vec![U256::ZERO, U256::MAX & keep, rng.word() & keep]
        }
    }
}

/// A dirty word for a parameter: outside its clean range, still a valid call (`a < 2^256`).
fn dirty(s: &Scalar, rng: &mut Rng) -> Option<U256> {
    match s {
        Scalar::Uint(256) | Scalar::Int(256) | Scalar::FixedBytes(32) => None,
        Scalar::Bool => Some(U256::from(2) + U256::from(rng.below(1000))),
        _ => Some(rng.word() | (U256::from(1) << 255usize)),
    }
}

fn values(p: &Param, rng: &mut Rng) -> Vec<Arg> {
    match p {
        Param::Word(s) => clean(s, rng).into_iter().map(Arg::W).collect(),
        Param::Array(s) => {
            let c = clean(s, rng);
            let pick = |rng: &mut Rng| c[rng.below(c.len() as u64) as usize];
            vec![
                Arg::A(vec![]),
                Arg::A(vec![c[1 % c.len()]]),
                Arg::A((0..3).map(|_| pick(rng)).collect()),
                Arg::A(c.clone()),
            ]
        }
        Param::Bytes => vec![
            Arg::B(vec![]),
            Arg::B(vec![0x41]),
            Arg::B((0..33).map(|_| rng.next() as u8).collect()),
        ],
    }
}

fn zero(p: &Param) -> Arg {
    match p {
        Param::Word(_) => Arg::W(U256::ZERO),
        Param::Array(_) => Arg::A(vec![]),
        Param::Bytes => Arg::B(vec![]),
    }
}

fn dirty_arg(p: &Param, rng: &mut Rng) -> Option<Arg> {
    match p {
        Param::Word(s) => dirty(s, rng).map(Arg::W),
        Param::Array(s) => dirty(s, rng).map(|d| Arg::A(vec![d])),
        Param::Bytes => None,
    }
}

fn word(n: usize) -> [u8; 32] {
    U256::from(n).to_be_bytes::<32>()
}

/// The ABI encoding of `args` (heads, then the tails of the dynamic ones).
pub(crate) fn encode(args: &[Arg]) -> Vec<u8> {
    let mut head = vec![];
    let mut tail: Vec<u8> = vec![];
    let head_len = 32 * args.len();
    for a in args {
        match a {
            Arg::W(w) => head.extend_from_slice(&w.to_be_bytes::<32>()),
            Arg::A(xs) => {
                head.extend_from_slice(&word(head_len + tail.len()));
                tail.extend_from_slice(&word(xs.len()));
                for x in xs {
                    tail.extend_from_slice(&x.to_be_bytes::<32>());
                }
            }
            Arg::B(b) => {
                head.extend_from_slice(&word(head_len + tail.len()));
                tail.extend_from_slice(&word(b.len()));
                tail.extend_from_slice(b);
                let pad = (32 - b.len() % 32) % 32;
                tail.extend(std::iter::repeat_n(0u8, pad));
            }
        }
    }
    head.extend(tail);
    head
}

/// The argument lists to try: all zeros, each parameter through its values with the others
/// zero, `random` random lists, and one dirty word per word parameter.
pub(crate) fn arg_lists(params: &[Param], random: usize, rng: &mut Rng) -> Vec<Vec<Arg>> {
    let zeros: Vec<Arg> = params.iter().map(zero).collect();
    let mut out = vec![zeros.clone()];
    for (i, p) in params.iter().enumerate() {
        for v in values(p, rng) {
            let mut a = zeros.clone();
            a[i] = v;
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    for _ in 0..random {
        let a: Vec<Arg> = params
            .iter()
            .map(|p| {
                let mut c = values(p, rng);
                let i = rng.below(c.len() as u64) as usize;
                c.swap_remove(i)
            })
            .collect();
        if !out.contains(&a) {
            out.push(a);
        }
    }
    for (i, p) in params.iter().enumerate() {
        if let Some(v) = dirty_arg(p, rng) {
            let mut a = zeros.clone();
            a[i] = v;
            out.push(a);
        }
    }
    out
}

/// The constructor argument lists a check deploys with: none without constructor parameters,
/// else the generator's first [`CONSTRUCTOR_TRIALS`] lists.
pub(crate) fn trials(ctor: &[Param], rng: &mut Rng) -> Vec<Vec<Arg>> {
    if ctor.is_empty() {
        return vec![vec![]];
    }
    let mut lists = arg_lists(ctor, CONSTRUCTOR_RANDOM, rng);
    lists.truncate(CONSTRUCTOR_TRIALS);
    lists
}

/// The draws the constructor's trials take from the generator. Each parameter takes its own
/// number, whatever the others are.
pub(crate) fn trial_draws(ctor: &[Param]) -> u64 {
    let mut rng = Rng(0);
    if !ctor.is_empty() {
        arg_lists(ctor, CONSTRUCTOR_RANDOM, &mut rng);
    }
    rng.draws_since(0)
}

/// Where a planned call starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// From this storage, as (slot, value) pairs, shared by the calls that start from it.
    Given(Rc<[(U256, U256)]>),
    /// At this step of its sequence, which starts from its deployment's storage and carries the
    /// storage of each call solc's bytecode returned from to the next.
    Sequence(usize),
}

/// One call the harness makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Planned {
    /// The function's position among the functions.
    pub(crate) function: usize,
    /// Its arguments.
    pub(crate) args: Vec<Arg>,
    /// Its value.
    pub(crate) value: U256,
    /// The position of the deployment it runs on among those solc's bytecode returned on.
    pub(crate) deployment: usize,
    /// Where it starts.
    pub(crate) start: Start,
}

/// Every call of a check, in the order the harness makes them: the single calls, then the
/// sequences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Schedule {
    pub(crate) calls: Vec<Planned>,
    /// The single calls, which come first.
    pub(crate) singles: usize,
}

/// The calls of a check of `functions` (each one's parameters, when the generator builds its
/// calls, and whether it is payable), on the deployments solc's bytecode returned on, each by
/// the storage it left, drawing from `rng` after the constructor's trials. For each deployment
/// it draws three starting storages beside the deployment's own; each function it builds calls
/// of is called on each of its argument lists from each of the four, once with value 1 on the
/// all-zero list, and when payable once more with value 1000. The sequences follow, each from a
/// deployment in turn, each call a random function on a random argument list. Refuses to make
/// more than `limit` calls, and more than [`MAX_CALLS`] whatever `limit` is.
pub(crate) fn schedule(
    functions: &[(Option<&[Param]>, bool)],
    deployed: &[&BTreeMap<U256, U256>],
    limit: usize,
    rng: &mut Rng,
) -> Result<Schedule, String> {
    let limit = limit.min(MAX_CALLS);
    let too_many = || {
        if limit == MAX_CALLS {
            format!("the generator makes more than {MAX_CALLS} calls")
        } else {
            format!("the generator makes more than the {limit} calls the report counts")
        }
    };
    let mut calls = vec![];
    for (d, storage) in deployed.iter().enumerate() {
        let s0: Rc<[(U256, U256)]> = storage.iter().map(|(k, v)| (*k, *v)).collect();
        let mut slots: Vec<U256> = storage.keys().copied().collect();
        for k in 0..4u64 {
            if !slots.contains(&U256::from(k)) {
                slots.push(U256::from(k));
            }
        }
        let s_small: Rc<[(U256, U256)]> =
            slots.iter().map(|k| (*k, U256::from(rng.below(1000)))).collect();
        let s_wide: Rc<[(U256, U256)]> = slots.iter().map(|k| (*k, rng.word())).collect();
        let s_high: Rc<[(U256, U256)]> =
            slots.iter().map(|k| (*k, U256::MAX - U256::from(rng.below(4)))).collect();
        for (f, (params, payable)) in functions.iter().enumerate() {
            let Some(params) = params else { continue };
            let lists = arg_lists(params, RANDOM, rng);
            let call = |args: &Vec<Arg>, value: u64, start: &Rc<[(U256, U256)]>| Planned {
                function: f,
                args: args.clone(),
                value: U256::from(value),
                deployment: d,
                start: Start::Given(start.clone()),
            };
            for a in &lists {
                for s in [&s0, &s_small, &s_wide, &s_high] {
                    calls.push(call(a, 0, s));
                }
                if calls.len() > limit {
                    return Err(too_many());
                }
            }
            calls.push(call(&lists[0], 1, &s0));
            if *payable {
                calls.push(call(&lists[0], PAYABLE_VALUE, &s_small));
            }
            if calls.len() > limit {
                return Err(too_many());
            }
        }
    }
    let singles = calls.len();
    let usable: Vec<(usize, &[Param])> =
        functions.iter().enumerate().filter_map(|(f, (p, _))| p.map(|p| (f, p))).collect();
    for n in 0..SEQUENCES {
        if usable.is_empty() || deployed.is_empty() {
            break;
        }
        for step in 0..SEQUENCE_CALLS {
            let (f, params) = usable[rng.below(usable.len() as u64) as usize];
            let lists = arg_lists(params, SEQUENCE_RANDOM, rng);
            let args = lists[rng.below(lists.len() as u64) as usize].clone();
            calls.push(Planned {
                function: f,
                args,
                value: U256::ZERO,
                deployment: n % deployed.len(),
                start: Start::Sequence(step),
            });
        }
    }
    if calls.len() > limit {
        return Err(too_many());
    }
    Ok(Schedule { calls, singles })
}

/// The fewest and the most calls [`schedule`] makes of a function with these parameters
/// (`None` when it builds none) on `deployments` deployments, whatever the draws, without
/// building any. On each deployment it calls each argument list from four storages, plus once
/// with value 1 and, when payable, once more; the sequences call it at most
/// [`SEQUENCE_CALLS_IN_ALL`] times. [`arg_lists`] always makes the all-zero list and one per
/// dirty word, and at most one more per value of each parameter and per random list; the
/// number of values and whether a word has a dirty one depend only on its type.
pub(crate) fn call_bounds(params: Option<&[Param]>, deployments: usize) -> (u64, u64) {
    let Some(params) = params else { return (0, 0) };
    if deployments == 0 {
        return (0, 0);
    }
    let mut rng = Rng(0);
    let dirty = params.iter().filter(|p| dirty_arg(p, &mut rng).is_some()).count() as u64;
    let values: u64 = params.iter().map(|p| values(p, &mut rng).len() as u64).sum();
    let (fewest, most) = (1 + dirty, 1 + dirty + values + RANDOM as u64);
    let d = deployments as u64;
    (d * (4 * fewest + 1), d * (4 * most + 2) + SEQUENCE_CALLS_IN_ALL as u64)
}

/// The numbers of draws the constructor's trials take from the generator, for each constructor
/// of these words whose trials from `seed` are the deployments' arguments (`args`): one run with
/// none without constructor parameters. Only the parameters the trials vary show in them (the
/// first, and the second when the first has one value besides zero); each other parameter only
/// takes draws, its own number whatever the others are ([`trial_draws`]).
pub(crate) fn constructor_draws(seed: u64, args: &[Vec<u8>]) -> Result<BTreeSet<u64>, String> {
    if let [only] = args
        && only.is_empty()
    {
        return Ok(BTreeSet::from([0]));
    }
    let refused = || {
        format!(
            "deployment arguments {:?} are not the trials the generator makes from seed {seed} \
             for a constructor of their words",
            args.iter()
                .map(|a| format!("0x{}", a.iter().map(|b| format!("{b:02x}")).collect::<String>()))
                .collect::<Vec<_>>()
        )
    };
    let n = args[0].len() / 32;
    if n == 0 || n > MAX_WORDS || args[0].len() % 32 != 0 {
        return Err(refused());
    }
    let scalars = scalars();
    let each: BTreeSet<u64> =
        scalars.iter().map(|s| trial_draws(&[Param::Word(s.clone())])).collect();
    let others = |count: usize| {
        let mut sums = BTreeSet::from([0u64]);
        for _ in 0..count {
            sums = sums.iter().flat_map(|s| each.iter().map(move |e| s + e)).collect();
        }
        sums
    };
    // The trials of a constructor starting with `shown`, the rest any words: they never reach
    // past the parameters they vary.
    let trials = |shown: &[Param]| -> Vec<Vec<u8>> {
        let mut ctor = shown.to_vec();
        ctor.resize(n, Param::Word(Scalar::Uint(256)));
        trials(&ctor, &mut Rng(seed)).iter().map(|a| encode(a)).collect()
    };
    let past = |lists: &[Vec<u8>], words: usize| {
        lists.iter().any(|l| l[32 * words..].iter().any(|b| *b != 0))
    };
    let mut draws = BTreeSet::new();
    let mut add = |shown: &[Param]| {
        let taken = trial_draws(shown);
        draws.extend(others(n - shown.len()).into_iter().map(|o| o + taken));
    };
    for first in &scalars {
        let shown = [Param::Word(first.clone())];
        let lists = trials(&shown);
        if !past(&lists, 1) {
            if lists == args {
                add(&shown);
            }
            continue;
        }
        for second in &scalars {
            let shown = [Param::Word(first.clone()), Param::Word(second.clone())];
            let lists = trials(&shown);
            if !past(&lists, 2) && lists == args {
                add(&shown);
            }
        }
    }
    if draws.is_empty() { Err(refused()) } else { Ok(draws) }
}

/// Refuses a check whose calls the reader would not regenerate: more than [`MAX_CALLS`] calls,
/// or more than [`MAX_WORK`] steps to regenerate them. For each of the `draws` numbers of draws
/// the constructor's trials may take ([`constructor_draws`]) the reader builds at most two
/// schedules (without and with the payable functions); each draws the four starting storages of
/// each of the `deployed` deployments (their slots and slots 0 to 3), looks at each of
/// `functions` functions on each deployment, and stops past the `calls` calls. The harness admits
/// its check through this before making a call and the reader a report before building one, so
/// the reader regenerates every check the harness completes.
pub(crate) fn admit(
    draws: usize,
    deployed: &[&BTreeMap<U256, U256>],
    functions: usize,
    calls: u64,
) -> Result<(), String> {
    if calls > MAX_CALLS as u64 {
        return Err(format!(
            "the check makes {calls} calls, more than the {MAX_CALLS} the generator makes"
        ));
    }
    let slots: u64 = deployed.iter().map(|s| s.len() as u64 + 4).sum();
    let schedule = calls
        .saturating_add(slots.saturating_mul(4))
        .saturating_add((functions as u64).saturating_mul(deployed.len() as u64));
    let work = (draws as u64).saturating_mul(2).saturating_mul(schedule);
    if work > MAX_WORK {
        return Err(format!(
            "regenerating the check takes {work} steps, more than the {MAX_WORK} the reader \
             takes: two schedules for each of the {draws} numbers of draws the constructor's \
             trials may take, each of {calls} calls, 4 starting storages of {slots} slots and \
             {functions} functions on each of {} deployments",
            deployed.len()
        ));
    }
    Ok(())
}

/// How a list of constructor words is written in the Lean file and its output.
pub(crate) fn ctor_key(w: &[U256]) -> String {
    w.iter().map(|w| format!("{w:x}")).collect::<Vec<_>>().join(",")
}

/// What SolidCore's construction did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Deploy {
    Returned(BTreeMap<U256, U256>),
    Failed,
    NoResult,
}

impl Deploy {
    /// The storage it left, when it returned.
    pub(crate) fn storage(&self) -> Option<&BTreeMap<U256, U256>> {
        match self {
            Self::Returned(m) => Some(m),
            _ => None,
        }
    }
}

/// A word Lean printed, exactly as `hexNat` prints one: lowercase, no leading zero (`0` for
/// zero), at most 64 digits.
pub(crate) fn lean_word(s: &str) -> Result<U256, String> {
    let canonical = !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && (s == "0" || !s.starts_with('0'));
    if !canonical {
        return Err(format!("bad word {s:?}"));
    }
    U256::from_str_radix(s, 16).map_err(|e| format!("bad word {s:?}: {e}"))
}

/// A storage map as Lean prints it (`storageLine`): `slot:value` pairs joined by `,` in
/// increasing slot order, each value nonzero (zero slots are left out). Anything else is
/// malformed, not an observation.
pub(crate) fn lean_storage(s: &str) -> Result<BTreeMap<U256, U256>, String> {
    let mut m = BTreeMap::new();
    if s.is_empty() {
        return Ok(m);
    }
    for kv in s.split(',') {
        let (k, v) = kv.split_once(':').ok_or_else(|| format!("bad storage entry {kv:?}"))?;
        let (k, v) = (lean_word(k)?, lean_word(v)?);
        if v.is_zero() {
            return Err(format!("storage entry {kv:?} has a zero value"));
        }
        if m.last_key_value().is_some_and(|(last, _)| *last >= k) {
            return Err(format!("storage slot {k:x} printed twice or out of order"));
        }
        m.insert(k, v);
    }
    Ok(m)
}

fn parse_deploy(d: &str) -> Result<Deploy, String> {
    Ok(match d {
        "failed" => Deploy::Failed,
        "none" => Deploy::NoResult,
        _ => Deploy::Returned(lean_storage(d.strip_prefix("returned st=").ok_or("bad DEPLOY")?)?),
    })
}

/// Lean's records as [`parse_records`] read them.
pub(crate) struct Records {
    /// SolidCore's construction without arguments (`DEPLOY`).
    pub(crate) deploy: Option<Deploy>,
    /// SolidCore's construction with each list of constructor words (`DEPLOYW`), by
    /// [`ctor_key`].
    pub(crate) deploy_args: BTreeMap<String, Deploy>,
    /// Whether the `END` line was printed.
    pub(crate) ended: bool,
}

/// Reads the records Lean's run printed to its standard output, in the one order the file
/// prints them: `DEPLOY`, each requested `DEPLOYW` in the order asked (`ctors`), `R 0` ..
/// `R n-1` for the `calls` calls, then `END` and nothing after it. Any other line, a blank one
/// included, is refused (the run's diagnostics go to standard error). `result` reads the rest
/// of each `R` line, by its call's position.
pub(crate) fn parse_records(
    out: &str,
    ctors: &[String],
    calls: usize,
    mut result: impl FnMut(usize, &str) -> Result<(), String>,
) -> Result<Records, String> {
    let mut deploy = None;
    let mut deploy_args = BTreeMap::new();
    let mut ended = false;
    let mut next_ctor = 0;
    let mut next_call = 0;
    for line in out.lines() {
        if ended {
            return Err(format!("Lean printed after END: {line:?}"));
        }
        if line == "CONTRACT refused" {
            return Err("SolidCore's type checker refuses the imported contract".into());
        }
        if let Some(d) = line.strip_prefix("DEPLOYW ") {
            let (w, d) = d.split_once(' ').ok_or("bad DEPLOYW")?;
            if deploy.is_none()
                || next_call > 0
                || ctors.get(next_ctor).map(String::as_str) != Some(w)
            {
                return Err(format!("Lean printed DEPLOYW {w} out of order or not asked for"));
            }
            next_ctor += 1;
            deploy_args.insert(w.to_string(), parse_deploy(d)?);
        } else if let Some(d) = line.strip_prefix("DEPLOY ") {
            if deploy.is_some() {
                return Err("Lean printed the deployment twice".into());
            }
            deploy = Some(parse_deploy(d)?);
        } else if let Some(r) = line.strip_prefix("R ") {
            let (i, rest) = r.split_once(' ').ok_or("bad R line")?;
            if deploy.is_none() || next_ctor != ctors.len() || i != next_call.to_string() {
                return Err(format!("Lean printed result {i:?} out of order"));
            }
            if next_call >= calls {
                return Err(format!("Lean printed result {i} for a call that does not exist"));
            }
            result(next_call, rest)?;
            next_call += 1;
        } else if line == "END" {
            ended = true;
        } else {
            return Err(format!("Lean printed a line that is no record: {line:?}"));
        }
    }
    Ok(Records { deploy, deploy_args, ended })
}
