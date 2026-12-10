//! The leaves of a loop's cut-point check: the input of [`crate::invariant`].
//!
//! This is the proposed `loop_leaves` document. Its types mirror the data solidity-lean computes,
//! constructor for constructor: `Verify/Phase3/Route/GenInfer.lean`'s `exportLeaves` (the MIR
//! loop's leaves with the tree of the source's own erasure) and
//! `Verify/LoopSource/Invariant/GenWhile.lean`'s `probe` (`srcJson`: the source loop of the while
//! route as a cut-point system, with its header's names, steps and initial words).
//!
//! | Rust | Lean |
//! | --- | --- |
//! | [`Word`] | `WExpr` (`SolidCore/Refinement/Generic/Tree.lean`) |
//! | [`OByte`] | `OByte` |
//! | [`Tree`] | `Tree` (`halt ok out writes logs`, `ite c t e`) |
//! | [`Fact`] | one entry of `Facts` (`WExpr × Bool`) |
//! | [`Out`] | `Out` (`exit T`, `back hs`) |
//! | [`Leaf`] | `Facts × Out` |
//! | [`LoopLeaves`] | `exportLeaves`'s and `srcJson`'s files |
//!
//! [`LoopLeaves`] serializes in the schema's style (externally tagged objects, integers as decimal
//! strings, like [`solar_certify_schema::invariant::WExpr`]). [`LoopLeaves::parse`] also reads the
//! positional `loop leaves 1` JSON the Lean exporters write today (`["lit", 5]`, `["back",
//! [...]]`), with exact integers: JSON numbers of any size, as Python's `json` writes them
//! ([`Word::legacy_json`] writes them the same way).

use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use solar_certify_schema::invariant::{BinOp, UnOp, WExpr};
use std::fmt;

/// `WExpr`: a word of the call.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(missing_docs)]
pub enum Word {
    Lit {
        #[serde(with = "dec")]
        n: U256,
    },
    Arg {
        i: u32,
    },
    Init {
        #[serde(with = "dec")]
        slot: U256,
    },
    Un {
        op: UnOp,
        a: Box<Self>,
    },
    Bin {
        op: BinOp,
        a: Box<Self>,
        b: Box<Self>,
    },
    Sinit {
        k: Box<Self>,
    },
    Sel {
        c: Box<Self>,
        a: Box<Self>,
        b: Box<Self>,
    },
    Hash {
        a: Box<Self>,
        b: Box<Self>,
    },
    Caller,
}

impl Word {
    /// `WExpr.lit n`.
    pub fn lit(n: U256) -> Self {
        Self::Lit { n }
    }

    /// `WExpr.lit n` of a small `n`.
    pub fn num(n: u64) -> Self {
        Self::Lit { n: U256::from(n) }
    }

    /// `WExpr.arg i`.
    pub fn arg(i: u32) -> Self {
        Self::Arg { i }
    }

    /// `WExpr.un op a`.
    pub fn un(op: UnOp, a: Self) -> Self {
        Self::Un { op, a: Box::new(a) }
    }

    /// `WExpr.bin op a b`.
    pub fn bin(op: BinOp, a: Self, b: Self) -> Self {
        Self::Bin { op, a: Box::new(a), b: Box::new(b) }
    }

    /// The schema's `WExpr`.
    pub fn to_schema(&self) -> WExpr {
        match self {
            Self::Lit { n } => WExpr::Lit { n: (*n).into() },
            Self::Arg { i } => WExpr::Arg { i: *i },
            Self::Init { slot } => WExpr::Init { slot: (*slot).into() },
            Self::Un { op, a } => WExpr::Un { op: *op, a: Box::new(a.to_schema()) },
            Self::Bin { op, a, b } => {
                WExpr::Bin { op: *op, a: Box::new(a.to_schema()), b: Box::new(b.to_schema()) }
            }
            Self::Sinit { k } => WExpr::Sinit { k: Box::new(k.to_schema()) },
            Self::Sel { c, a, b } => WExpr::Sel {
                c: Box::new(c.to_schema()),
                a: Box::new(a.to_schema()),
                b: Box::new(b.to_schema()),
            },
            Self::Hash { a, b } => {
                WExpr::Hash { a: Box::new(a.to_schema()), b: Box::new(b.to_schema()) }
            }
            Self::Caller => WExpr::Caller,
        }
    }

    /// The positional JSON value the Lean exporters write (`GenInfer.wj`), integers as JSON
    /// numbers of any size.
    pub fn legacy_json(&self) -> json::J {
        use json::J;
        let tag = |t: &str, mut xs: Vec<J>| {
            xs.insert(0, J::Str(t.into()));
            J::Arr(xs)
        };
        match self {
            Self::Lit { n } => tag("lit", vec![J::Num(n.to_string())]),
            Self::Arg { i } => tag("arg", vec![J::Num(i.to_string())]),
            Self::Init { slot } => tag("init", vec![J::Num(slot.to_string())]),
            Self::Un { op, a } => tag("un", vec![J::Str(un_name(*op).into()), a.legacy_json()]),
            Self::Bin { op, a, b } => {
                tag("bin", vec![J::Str(bin_name(*op).into()), a.legacy_json(), b.legacy_json()])
            }
            Self::Sinit { k } => tag("sinit", vec![k.legacy_json()]),
            Self::Sel { c, a, b } => {
                tag("sel", vec![c.legacy_json(), a.legacy_json(), b.legacy_json()])
            }
            Self::Hash { a, b } => tag("hash", vec![a.legacy_json(), b.legacy_json()]),
            Self::Caller => tag("caller", vec![]),
        }
    }

    /// The positional JSON the Lean exporters write (`GenInfer.wj`), with spaces after separators:
    /// the key the inference orders linear terms by.
    pub fn legacy(&self) -> String {
        let mut s = String::new();
        self.write_legacy(&mut s);
        s
    }

    fn write_legacy(&self, s: &mut String) {
        use fmt::Write;
        match self {
            Self::Lit { n } => write!(s, "[\"lit\", {n}]").unwrap(),
            Self::Arg { i } => write!(s, "[\"arg\", {i}]").unwrap(),
            Self::Init { slot } => write!(s, "[\"init\", {slot}]").unwrap(),
            Self::Un { op, a } => {
                write!(s, "[\"un\", \"{}\", ", un_name(*op)).unwrap();
                a.write_legacy(s);
                s.push(']');
            }
            Self::Bin { op, a, b } => {
                write!(s, "[\"bin\", \"{}\", ", bin_name(*op)).unwrap();
                a.write_legacy(s);
                s.push_str(", ");
                b.write_legacy(s);
                s.push(']');
            }
            Self::Sinit { k } => {
                s.push_str("[\"sinit\", ");
                k.write_legacy(s);
                s.push(']');
            }
            Self::Sel { c, a, b } => {
                s.push_str("[\"sel\", ");
                c.write_legacy(s);
                s.push_str(", ");
                a.write_legacy(s);
                s.push_str(", ");
                b.write_legacy(s);
                s.push(']');
            }
            Self::Hash { a, b } => {
                s.push_str("[\"hash\", ");
                a.write_legacy(s);
                s.push_str(", ");
                b.write_legacy(s);
                s.push(']');
            }
            Self::Caller => s.push_str("[\"caller\"]"),
        }
    }
}

/// `GenInfer.unS`.
pub fn un_name(op: UnOp) -> &'static str {
    match op {
        UnOp::Iszero => "iszero",
        UnOp::Not => "not",
    }
}

/// `GenInfer.binS`.
pub fn bin_name(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Lt => "lt",
        BinOp::Gt => "gt",
        BinOp::Eq => "eq",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Xor => "xor",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
        BinOp::Byte => "byte",
        // NOTE: the inference builds no `mod` word; this only names one the schema reads.
        BinOp::Mod => "mod",
    }
}

fn un_of(s: &str) -> Option<UnOp> {
    Some(match s {
        "iszero" => UnOp::Iszero,
        "not" => UnOp::Not,
        _ => return None,
    })
}

fn bin_of(s: &str) -> Option<BinOp> {
    Some(match s {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "lt" => BinOp::Lt,
        "gt" => BinOp::Gt,
        "eq" => BinOp::Eq,
        "and" => BinOp::And,
        "or" => BinOp::Or,
        "xor" => BinOp::Xor,
        "shl" => BinOp::Shl,
        "shr" => BinOp::Shr,
        "byte" => BinOp::Byte,
        _ => return None,
    })
}

/// `OByte`: one output byte.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum OByte {
    /// `OByte.lit b`.
    Lit {
        /// The byte.
        b: u8,
    },
    /// `OByte.byteOf e i`: byte `i` (big-endian) of `e`.
    ByteOf {
        /// The word.
        e: Word,
        /// The byte's index.
        i: u32,
    },
}

/// `Tree`: how a call ends.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Tree {
    /// `Tree.halt ok out writes logs` (only the number of logs is exported).
    Halt {
        /// Whether the call succeeds.
        ok: bool,
        /// The output bytes.
        out: Vec<OByte>,
        /// The storage writes, key and value.
        writes: Vec<(Word, Word)>,
        /// The number of logs.
        logs: usize,
    },
    /// `Tree.ite c t e`: `t` when `c` is not zero.
    Ite {
        /// The condition.
        c: Word,
        /// The tree when `c` is not zero.
        t: Box<Self>,
        /// The tree when `c` is zero.
        e: Box<Self>,
    },
}

/// One entry of `Facts`: `e` is not zero (`b`) or zero (`!b`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    /// The word.
    pub e: Word,
    /// Whether it is not zero.
    pub b: bool,
}

/// `Out`: where a leaf goes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Out {
    /// `Out.exit T`: the call ends as `T`.
    Exit {
        /// The end.
        tree: Tree,
    },
    /// `Out.back hs`: back to the header with header words `hs`.
    Back {
        /// The header words.
        words: Vec<Word>,
    },
}

/// `Facts × Out`: under the facts, the run goes to `out`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    /// The path's facts.
    pub facts: Vec<Fact>,
    /// Where it goes.
    pub out: Out,
}

/// The while route's source header (`GenWhile.srcJson`): what the `@custom:invariant` translation
/// reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhileHeader {
    /// The header's names, in its order (`namesOf`): header word `j` is argument `nargs + j`.
    pub names: Vec<String>,
    /// The function's parameter names.
    pub params: Vec<String>,
    /// The words after the loop, fitted to concrete runs (`exitOf`).
    pub exits: Vec<Word>,
    /// The word each header word steps to (`stepsOf`).
    pub steps: Vec<Word>,
    /// The word each header word holds before the loop (`initsOf`).
    pub inits: Vec<Word>,
}

/// The leaves of one loop's cut-point check (the proposed `loop_leaves` document).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopLeaves {
    /// The function's name, when the exporter gives it (`fn`).
    pub function: Option<String>,
    /// The loop these leaves are about, by its index in the contract's `source_facts.loops`
    /// (`loop`): required in the schema-style document, which states it, and absent from the
    /// positional format, which does not.
    #[serde(rename = "loop")]
    pub r#loop: Option<u32>,
    /// Its selector (`sel`).
    pub selector: u32,
    /// The number of call words (`n`): header word `k` is argument `nargs + k`.
    pub nargs: u32,
    /// The number of header words (`cut.nhw`).
    pub nhw: u32,
    /// The cut's cases (`cut.cases`).
    pub cases: Vec<Vec<Fact>>,
    /// The entry run's leaves (`le`).
    pub entry: Vec<Leaf>,
    /// One iteration's leaves (`li`).
    pub iteration: Vec<Leaf>,
    /// The property: the tree every end must be, when the exporter gives it (`T`).
    pub tree: Option<Tree>,
    /// Where the tree comes from (`erasure`, `while source`).
    pub tree_source: Option<String>,
    /// The while route's source header.
    pub header: Option<WhileHeader>,
}

/// The positional format's name.
pub const LEGACY_FORMAT: &str = "loop leaves 1";

/// Why leaves do not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeavesError(pub String);

impl fmt::Display for LeavesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "loop leaves: {}", self.0)
    }
}

impl std::error::Error for LeavesError {}

fn err<T>(s: impl Into<String>) -> Result<T, LeavesError> {
    Err(LeavesError(s.into()))
}

impl LoopLeaves {
    /// Reads either the schema-style document or the positional `loop leaves 1` JSON.
    pub fn parse(text: &str) -> Result<Self, LeavesError> {
        let j = json::parse(text).map_err(LeavesError)?;
        let is_legacy = matches!(j.get("format"), Some(json::J::Str(s)) if s == LEGACY_FORMAT);
        if !is_legacy {
            let leaves: Self =
                serde_json::from_str(text).map_err(|e| LeavesError(e.to_string()))?;
            if leaves.r#loop.is_none() {
                return err("no loop: a loop_leaves document names the loop it is about");
            }
            return Ok(leaves);
        }
        Self::from_legacy(&j)
    }

    /// The positional `loop leaves 1` JSON, already read.
    pub fn from_legacy(j: &json::J) -> Result<Self, LeavesError> {
        use json::J;
        let field = |k: &str| j.get(k).ok_or_else(|| LeavesError(format!("no field {k}")));
        let opt_str = |k: &str| match j.get(k) {
            Some(J::Str(s)) => Some(s.clone()),
            _ => None,
        };
        let header = match (j.get("names"), j.get("steps"), j.get("inits")) {
            (Some(names), Some(steps), Some(inits)) => Some(WhileHeader {
                names: strs(names)?,
                params: j.get("params").map(strs).transpose()?.unwrap_or_default(),
                exits: j.get("exits").or(j.get("exit")).map(words).transpose()?.unwrap_or_default(),
                steps: words(steps)?,
                inits: words(inits)?,
            }),
            _ => None,
        };
        Ok(Self {
            function: opt_str("fn"),
            r#loop: None,
            selector: num(field("sel")?)?,
            nargs: num(field("n")?)?,
            nhw: num(field("nhw")?)?,
            cases: arr(field("cases")?)?.iter().map(facts).collect::<Result<_, _>>()?,
            entry: leaves(field("le")?)?,
            iteration: leaves(field("li")?)?,
            tree: j.get("T").map(tree).transpose()?,
            tree_source: opt_str("tree_source"),
            header,
        })
    }
}

fn arr(j: &json::J) -> Result<&[json::J], LeavesError> {
    match j {
        json::J::Arr(xs) => Ok(xs),
        _ => err("expected a list"),
    }
}

fn tag(j: &json::J) -> Result<(&str, &[json::J]), LeavesError> {
    let xs = arr(j)?;
    match xs.first() {
        Some(json::J::Str(t)) => Ok((t, &xs[1..])),
        _ => err("expected a tagged list"),
    }
}

fn big(j: &json::J) -> Result<U256, LeavesError> {
    // NOTE: earlier builds wrote candidate words past 2^53 as decimal strings; those still read.
    let (json::J::Num(s) | json::J::Str(s)) = j else { return err("expected a number") };
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return err(format!("not a word: {s}"));
    }
    U256::from_str_radix(s, 10).map_err(|_| LeavesError(format!("not a word: {s}")))
}

fn num<T: std::str::FromStr>(j: &json::J) -> Result<T, LeavesError> {
    match j {
        json::J::Num(s) => s.parse().map_err(|_| LeavesError(format!("number out of range: {s}"))),
        _ => err("expected a number"),
    }
}

fn boolean(j: &json::J) -> Result<bool, LeavesError> {
    match j {
        json::J::Bool(b) => Ok(*b),
        _ => err("expected a boolean"),
    }
}

fn strs(j: &json::J) -> Result<Vec<String>, LeavesError> {
    arr(j)?
        .iter()
        .map(|x| match x {
            json::J::Str(s) => Ok(s.clone()),
            _ => err("expected a string"),
        })
        .collect()
}

fn words(j: &json::J) -> Result<Vec<Word>, LeavesError> {
    arr(j)?.iter().map(word).collect()
}

fn args<'a, const N: usize>(
    xs: &'a [json::J],
    what: &str,
) -> Result<&'a [json::J; N], LeavesError> {
    <&[json::J; N]>::try_from(xs).map_err(|_| LeavesError(format!("bad {what}")))
}

/// Refuses a value `depth` levels into a positional one past [`crate::MAX_DEPTH`]: the readers
/// recurse once per level, and a value built in memory has no reader's bound.
pub(crate) fn deeper(depth: usize) -> Result<usize, LeavesError> {
    if depth >= crate::MAX_DEPTH {
        return err(format!("nested deeper than {} levels", crate::MAX_DEPTH));
    }
    Ok(depth + 1)
}

/// A positional word (`GenInfer.wj`).
pub fn word(j: &json::J) -> Result<Word, LeavesError> {
    word_at(j, 0)
}

/// A positional word `depth` levels into a value.
pub(crate) fn word_at(j: &json::J, depth: usize) -> Result<Word, LeavesError> {
    let d = deeper(depth)?;
    let (t, xs) = tag(j)?;
    let b = |x: &json::J| word_at(x, d).map(Box::new);
    Ok(match t {
        "lit" => Word::Lit { n: big(&args::<1>(xs, t)?[0])? },
        "arg" => Word::Arg { i: num(&args::<1>(xs, t)?[0])? },
        "init" => Word::Init { slot: big(&args::<1>(xs, t)?[0])? },
        "un" => {
            let [op, a] = args::<2>(xs, t)?;
            let json::J::Str(op) = op else { return err("bad un") };
            let op = un_of(op).ok_or_else(|| LeavesError(format!("unknown unary {op}")))?;
            Word::Un { op, a: b(a)? }
        }
        "bin" => {
            let [op, a, c] = args::<3>(xs, t)?;
            let json::J::Str(op) = op else { return err("bad bin") };
            let op = bin_of(op).ok_or_else(|| LeavesError(format!("unknown binary {op}")))?;
            Word::Bin { op, a: b(a)?, b: b(c)? }
        }
        "sinit" => Word::Sinit { k: b(&args::<1>(xs, t)?[0])? },
        "sel" => {
            let [c, a, e] = args::<3>(xs, t)?;
            Word::Sel { c: b(c)?, a: b(a)?, b: b(e)? }
        }
        "hash" => {
            let [a, c] = args::<2>(xs, t)?;
            Word::Hash { a: b(a)?, b: b(c)? }
        }
        "caller" => Word::Caller,
        _ => return err(format!("unknown word {t}")),
    })
}

fn obyte(j: &json::J, depth: usize) -> Result<OByte, LeavesError> {
    let d = deeper(depth)?;
    let (t, xs) = tag(j)?;
    Ok(match t {
        "blit" => OByte::Lit { b: num(&args::<1>(xs, t)?[0])? },
        "byteOf" => {
            let [e, i] = args::<2>(xs, t)?;
            OByte::ByteOf { e: word_at(e, d)?, i: num(i)? }
        }
        _ => return err(format!("unknown byte {t}")),
    })
}

/// A positional tree (`GenInfer.tj`).
pub fn tree(j: &json::J) -> Result<Tree, LeavesError> {
    tree_at(j, 0)
}

fn tree_at(j: &json::J, depth: usize) -> Result<Tree, LeavesError> {
    let d = deeper(depth)?;
    let (t, xs) = tag(j)?;
    Ok(match t {
        "halt" => {
            let [ok, out, ws, logs] = args::<4>(xs, t)?;
            Tree::Halt {
                ok: boolean(ok)?,
                out: arr(out)?.iter().map(|o| obyte(o, d)).collect::<Result<_, _>>()?,
                writes: arr(ws)?
                    .iter()
                    .map(|w| {
                        let [k, v] = args::<2>(arr(w)?, "write")?;
                        Ok((word_at(k, d)?, word_at(v, d)?))
                    })
                    .collect::<Result<_, _>>()?,
                logs: num(logs)?,
            }
        }
        "ite" => {
            let [c, a, e] = args::<3>(xs, t)?;
            Tree::Ite {
                c: word_at(c, d)?,
                t: Box::new(tree_at(a, d)?),
                e: Box::new(tree_at(e, d)?),
            }
        }
        _ => return err(format!("unknown tree {t}")),
    })
}

/// Positional facts (`GenInfer.kj`).
pub fn facts(j: &json::J) -> Result<Vec<Fact>, LeavesError> {
    arr(j)?
        .iter()
        .map(|p| {
            let [e, b] = args::<2>(arr(p)?, "fact")?;
            Ok(Fact { e: word(e)?, b: boolean(b)? })
        })
        .collect()
}

/// Positional leaves (`GenInfer.lj`).
pub fn leaves(j: &json::J) -> Result<Vec<Leaf>, LeavesError> {
    arr(j)?
        .iter()
        .map(|p| {
            let [k, o] = args::<2>(arr(p)?, "leaf")?;
            let (t, xs) = tag(o)?;
            let out = match t {
                "exit" => Out::Exit { tree: tree(&args::<1>(xs, t)?[0])? },
                "back" => Out::Back { words: words(&args::<1>(xs, t)?[0])? },
                _ => return err(format!("unknown out {t}")),
            };
            Ok(Leaf { facts: facts(k)?, out })
        })
        .collect()
}

/// Decimal strings for words (the schema's `Int`).
mod dec {
    use alloy_primitives::U256;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(n: &U256, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(n)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<U256, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// A JSON reader and writer that keeps every number's digits (the Lean exporters and Python's
/// `json` write words of any size as bare numbers).
pub mod json {
    use serde::{Serialize, Serializer, ser::Error as _};
    use serde_json::{Value, value::RawValue};
    use std::fmt;

    /// A JSON value with numbers as their text.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    #[allow(missing_docs)]
    pub enum J {
        #[default]
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<Self>),
        Obj(Vec<(String, Self)>),
    }

    impl J {
        /// An object's field.
        pub fn get(&self, k: &str) -> Option<&Self> {
            match self {
                Self::Obj(kv) => kv.iter().find(|(x, _)| x == k).map(|(_, v)| v),
                _ => None,
            }
        }

        /// Sets an object's field (nothing on any other value). A new field goes before the first
        /// greater name, which keeps sorted fields sorted, as a `serde_json::Value`'s are.
        pub fn insert(&mut self, k: &str, v: Self) {
            let Self::Obj(kv) = self else { return };
            if let Some((_, slot)) = kv.iter_mut().find(|(x, _)| x == k) {
                *slot = v;
                return;
            }
            let at = kv.iter().position(|(x, _)| x.as_str() > k).unwrap_or(kv.len());
            kv.insert(at, (k.into(), v));
        }
    }

    impl From<Value> for J {
        fn from(v: Value) -> Self {
            match v {
                Value::Null => Self::Null,
                Value::Bool(b) => Self::Bool(b),
                Value::Number(n) => Self::Num(n.to_string()),
                Value::String(s) => Self::Str(s),
                Value::Array(xs) => Self::Arr(xs.into_iter().map(Self::from).collect()),
                Value::Object(kv) => {
                    Self::Obj(kv.into_iter().map(|(k, v)| (k, v.into())).collect())
                }
            }
        }
    }

    /// Numbers are written as their text, so words of any size stay JSON numbers with
    /// `serde_json`'s serializer.
    impl Serialize for J {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            match self {
                Self::Null => s.serialize_unit(),
                Self::Bool(b) => s.serialize_bool(*b),
                Self::Num(n) => {
                    RawValue::from_string(n.clone()).map_err(S::Error::custom)?.serialize(s)
                }
                Self::Str(x) => s.serialize_str(x),
                Self::Arr(xs) => s.collect_seq(xs),
                Self::Obj(kv) => s.collect_map(kv.iter().map(|(k, v)| (k, v))),
            }
        }
    }

    /// The compact JSON text.
    impl fmt::Display for J {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&serde_json::to_string(self).map_err(|_| fmt::Error)?)
        }
    }

    /// An object's field, or `Null` (as `serde_json::Value` indexes).
    impl std::ops::Index<&str> for J {
        type Output = Self;

        fn index(&self, k: &str) -> &Self {
            static NULL: J = J::Null;
            self.get(k).unwrap_or(&NULL)
        }
    }

    impl PartialEq<&str> for J {
        fn eq(&self, other: &&str) -> bool {
            matches!(self, Self::Str(s) if s == other)
        }
    }

    /// Parses one JSON value, refusing one nested deeper than [`crate::MAX_DEPTH`] or with more
    /// than [`crate::MAX_NODES`] values.
    pub fn parse(text: &str) -> Result<J, String> {
        let mut p = P { s: text.as_bytes(), i: 0, depth: 0, nodes: 0 };
        let v = p.value()?;
        p.ws();
        if p.i != p.s.len() {
            return Err(format!("trailing data at byte {}", p.i));
        }
        Ok(v)
    }

    struct P<'a> {
        s: &'a [u8],
        i: usize,
        depth: usize,
        nodes: usize,
    }

    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }

        fn eat(&mut self, c: u8) -> Result<(), String> {
            self.ws();
            if self.s.get(self.i) == Some(&c) {
                self.i += 1;
                Ok(())
            } else {
                Err(format!("expected '{}' at byte {}", c as char, self.i))
            }
        }

        fn lit(&mut self, w: &str, v: J) -> Result<J, String> {
            if self.s[self.i..].starts_with(w.as_bytes()) {
                self.i += w.len();
                Ok(v)
            } else {
                Err(format!("bad literal at byte {}", self.i))
            }
        }

        fn value(&mut self) -> Result<J, String> {
            self.ws();
            self.nodes += 1;
            if self.nodes > crate::MAX_NODES {
                return Err(format!("more than {} values at byte {}", crate::MAX_NODES, self.i));
            }
            match self.s.get(self.i) {
                None => Err("unexpected end".into()),
                Some(b'n') => self.lit("null", J::Null),
                Some(b't') => self.lit("true", J::Bool(true)),
                Some(b'f') => self.lit("false", J::Bool(false)),
                Some(b'"') => self.string().map(J::Str),
                Some(b'[') => self.nested(Self::array),
                Some(b'{') => self.nested(Self::object),
                Some(c) if *c == b'-' || c.is_ascii_digit() => {
                    let start = self.i;
                    self.i += 1;
                    while self.i < self.s.len()
                        && matches!(self.s[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                    {
                        self.i += 1;
                    }
                    Ok(J::Num(String::from_utf8_lossy(&self.s[start..self.i]).into_owned()))
                }
                Some(_) => Err(format!("unexpected byte at {}", self.i)),
            }
        }

        /// A list or object one level down, refused past [`crate::MAX_DEPTH`] (the reader
        /// recurses once per level).
        fn nested(&mut self, f: fn(&mut Self) -> Result<J, String>) -> Result<J, String> {
            if self.depth == crate::MAX_DEPTH {
                return Err(format!(
                    "nested deeper than {} levels at byte {}",
                    crate::MAX_DEPTH,
                    self.i
                ));
            }
            self.depth += 1;
            let v = f(self);
            self.depth -= 1;
            v
        }

        fn array(&mut self) -> Result<J, String> {
            self.i += 1;
            let mut xs = Vec::new();
            self.ws();
            if self.s.get(self.i) == Some(&b']') {
                self.i += 1;
                return Ok(J::Arr(xs));
            }
            loop {
                xs.push(self.value()?);
                self.ws();
                match self.s.get(self.i) {
                    Some(b',') => self.i += 1,
                    Some(b']') => {
                        self.i += 1;
                        return Ok(J::Arr(xs));
                    }
                    _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
                }
            }
        }

        fn object(&mut self) -> Result<J, String> {
            self.i += 1;
            let mut kv = Vec::new();
            self.ws();
            if self.s.get(self.i) == Some(&b'}') {
                self.i += 1;
                return Ok(J::Obj(kv));
            }
            loop {
                self.ws();
                let k = self.string()?;
                self.eat(b':')?;
                kv.push((k, self.value()?));
                self.ws();
                match self.s.get(self.i) {
                    Some(b',') => self.i += 1,
                    Some(b'}') => {
                        self.i += 1;
                        return Ok(J::Obj(kv));
                    }
                    _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
                }
            }
        }

        fn string(&mut self) -> Result<String, String> {
            self.eat(b'"')?;
            let mut out = Vec::new();
            loop {
                let Some(&c) = self.s.get(self.i) else { return Err("unterminated string".into()) };
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                    b'\\' => {
                        let Some(&e) = self.s.get(self.i) else {
                            return Err("unterminated escape".into());
                        };
                        self.i += 1;
                        match e {
                            b'n' => out.push(b'\n'),
                            b't' => out.push(b'\t'),
                            b'r' => out.push(b'\r'),
                            b'b' => out.push(8),
                            b'f' => out.push(12),
                            b'u' => {
                                let hex = self.s.get(self.i..self.i + 4).ok_or("bad escape")?;
                                let hex = std::str::from_utf8(hex).map_err(|e| e.to_string())?;
                                let code =
                                    u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                                self.i += 4;
                                let ch = char::from_u32(code).unwrap_or('\u{fffd}');
                                let mut buf = [0; 4];
                                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            }
                            other => out.push(other),
                        }
                    }
                    _ => out.push(c),
                }
            }
        }
    }
}
