//! The external functions of a contract, from solc's ABI and method identifiers, and the valid
//! calls of each: a selector and its arguments. A word argument may be any word (the published
//! statement's `fullScopeValue`: every argument below 2^256), so dirty words are valid calls
//! too. Dynamic arrays of words, `bytes` and `string` are encoded as the ABI lays them out.

use crate::obs::Call;
use alloy_primitives::U256;
use serde::Deserialize;

/// One parameter of solc's JSON ABI.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AbiParam {
    #[allow(dead_code)]
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[allow(dead_code)]
    pub internal_type: Option<String>,
    pub components: Option<Vec<AbiParam>>,
    #[allow(dead_code)]
    pub indexed: Option<bool>,
}

/// One entry of solc's JSON ABI, by its `type`.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum AbiItem {
    #[serde(rename_all = "camelCase")]
    Function {
        name: String,
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        outputs: Vec<AbiParam>,
        state_mutability: String,
    },
    #[serde(rename_all = "camelCase")]
    Constructor {
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        state_mutability: String,
    },
    Event {
        #[allow(dead_code)]
        name: String,
        #[allow(dead_code)]
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        anonymous: bool,
    },
    Error {
        #[allow(dead_code)]
        name: String,
        #[allow(dead_code)]
        inputs: Vec<AbiParam>,
    },
    #[serde(rename_all = "camelCase")]
    Fallback {
        #[allow(dead_code)]
        state_mutability: String,
    },
    #[serde(rename_all = "camelCase")]
    Receive {
        #[allow(dead_code)]
        state_mutability: String,
    },
}

/// A word-sized parameter type the generator knows the clean range of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scalar {
    Uint(u32),
    Int(u32),
    Address,
    Bool,
    FixedBytes(u32),
}

/// One parameter as the generator builds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Param {
    /// One head word (a static array or struct is flattened into these).
    Word(Scalar),
    /// A dynamic array of words.
    Array(Scalar),
    /// `bytes` or `string`.
    Bytes,
}

/// One argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    W(U256),
    A(Vec<U256>),
    B(Vec<u8>),
}

/// One external function (or the constructor, with an empty selector).
#[derive(Clone, Debug)]
pub struct Function {
    pub signature: String,
    pub selector: Vec<u8>,
    pub payable: bool,
    /// Its parameters, or why the generator cannot build its calls.
    pub params: Result<Vec<Param>, String>,
}

fn scalar(ty: &str) -> Option<Scalar> {
    if let Some(n) = ty.strip_prefix("uint") {
        return Some(Scalar::Uint(if n.is_empty() { 256 } else { n.parse().ok()? }));
    }
    if let Some(n) = ty.strip_prefix("int") {
        return Some(Scalar::Int(if n.is_empty() { 256 } else { n.parse().ok()? }));
    }
    match ty {
        "address" => return Some(Scalar::Address),
        "bool" => return Some(Scalar::Bool),
        _ => {}
    }
    if let Some(n) = ty.strip_prefix("bytes") {
        if !n.is_empty() {
            return Some(Scalar::FixedBytes(n.parse().ok()?));
        }
    }
    None
}

/// The static words of a parameter (a static array or struct of words flattened).
fn words(param: &AbiParam) -> Result<Vec<Scalar>, String> {
    let ty = param.ty.as_str();
    if let Some(open) = ty.rfind('[') {
        let inner = &ty[..open];
        let len = &ty[open + 1..ty.len() - 1];
        let n: usize =
            len.parse().map_err(|_| format!("dynamic array {ty} inside a static type"))?;
        let mut sub = param.clone();
        sub.ty = inner.to_string();
        let w = words(&sub)?;
        return Ok((0..n).flat_map(|_| w.clone()).collect());
    }
    if ty == "tuple" {
        let mut out = vec![];
        for c in param.components.as_ref().ok_or("tuple without components")? {
            out.extend(words(c)?);
        }
        return Ok(out);
    }
    scalar(ty).map(|s| vec![s]).ok_or_else(|| format!("unsupported type {ty}"))
}

fn params_of(param: &AbiParam) -> Result<Vec<Param>, String> {
    let ty = param.ty.as_str();
    if ty == "bytes" || ty == "string" {
        return Ok(vec![Param::Bytes]);
    }
    if let Some(inner) = ty.strip_suffix("[]") {
        return scalar(inner)
            .map(|s| vec![Param::Array(s)])
            .ok_or_else(|| format!("dynamic array of {inner}"));
    }
    Ok(words(param)?.into_iter().map(Param::Word).collect())
}

fn canonical(param: &AbiParam) -> String {
    let ty = param.ty.as_str();
    if let Some(rest) = ty.strip_prefix("tuple") {
        let inner: Vec<String> = param.components.iter().flatten().map(canonical).collect();
        return format!("({}){rest}", inner.join(","));
    }
    ty.to_string()
}

fn inputs(inputs: &[AbiParam]) -> Result<Vec<Param>, String> {
    inputs.iter().map(params_of).collect::<Result<Vec<_>, _>>().map(|v| v.concat())
}

/// The external functions in `abi` with selectors from `hashes` (solc's method identifiers).
pub fn functions(
    abi: &[AbiItem],
    hashes: &std::collections::BTreeMap<String, String>,
) -> Result<Vec<Function>, String> {
    let mut out = vec![];
    for item in abi {
        let AbiItem::Function { name, inputs: ins, state_mutability, .. } = item else { continue };
        let signature =
            format!("{name}({})", ins.iter().map(canonical).collect::<Vec<_>>().join(","));
        let sel = hashes
            .get(&signature)
            .ok_or_else(|| format!("solc gives no method identifier for {signature}"))?;
        let selector = crate::obs::unhex(sel)?;
        let payable = state_mutability == "payable";
        out.push(Function { signature, selector, payable, params: inputs(ins) });
    }
    Ok(out)
}

/// The constructor's parameters (none when the ABI declares no constructor).
pub fn constructor(abi: &[AbiItem]) -> Result<Vec<Param>, String> {
    match abi.iter().find_map(|i| match i {
        AbiItem::Constructor { inputs: ins, .. } => Some(ins),
        _ => None,
    }) {
        None => Ok(vec![]),
        Some(ins) => inputs(ins),
    }
}

/// A small deterministic generator (splitmix64), so a run is reproducible from its seed.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    pub fn word(&mut self) -> U256 {
        U256::from_limbs([self.next(), self.next(), self.next(), self.next()])
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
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
        Scalar::Address => vec![
            U256::ZERO,
            U256::from(crate::evm::CALLER),
            U256::from(crate::evm::SELF),
            rng.word() & mask(160),
        ],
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
pub fn encode(args: &[Arg]) -> Vec<u8> {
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
pub fn arg_lists(params: &[Param], random: usize, rng: &mut Rng) -> Vec<Vec<Arg>> {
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

/// A call of `f` on `args` with `value` from `storage`.
pub fn call(f: &Function, args: &[Arg], value: U256, storage: &[(U256, U256)]) -> Call {
    let mut data = f.selector.clone();
    data.extend(encode(args));
    Call { caller: crate::evm::CALLER, data, value, storage: storage.to_vec() }
}
