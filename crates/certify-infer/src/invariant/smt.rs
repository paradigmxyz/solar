//! The SMT-LIB encoding of words and formulas (exactly `WExpr.eval` over naturals below 2^256),
//! z3 as a process, and z3's answers read back.

use super::{Fm, Unsupported, Z, dedup, wnorm};
use crate::leaves::Word;
use solar_certify_schema::invariant::{BinOp, UnOp};
use std::{
    io::Write,
    process::{Command, Stdio},
};

/// 2^256.
pub const W: &str =
    "115792089237316195423570985008687907853269984665640564039457584007913129639936";
/// 2^256 - 1.
pub const W1: &str =
    "115792089237316195423570985008687907853269984665640564039457584007913129639935";

fn unsupported_word(e: &Word) -> Unsupported {
    let s = e.legacy();
    Unsupported(format!("word {}", s.chars().take(80).collect::<String>()))
}

/// A word's SMT term; `env` gives the term of an argument or storage word.
pub fn smt_word(e: &Word, env: &dyn Fn(&Word) -> String) -> Result<String, Unsupported> {
    let w = |x: &Word| smt_word(x, env);
    Ok(match e {
        Word::Lit { n } => n.to_string(),
        Word::Arg { .. } | Word::Init { .. } => env(e),
        Word::Un { op: UnOp::Iszero, a } => format!("(ite (= {} 0) 1 0)", w(a)?),
        Word::Un { op: UnOp::Not, a } => format!("(- {W1} {})", w(a)?),
        Word::Bin { op, a, b } => {
            let (a, b) = (w(a)?, w(b)?);
            match op {
                BinOp::Add => format!("(ite (< (+ {a} {b}) {W}) (+ {a} {b}) (- (+ {a} {b}) {W}))"),
                BinOp::Sub => format!("(ite (>= {a} {b}) (- {a} {b}) (+ (- {a} {b}) {W}))"),
                BinOp::Lt => format!("(ite (< {a} {b}) 1 0)"),
                BinOp::Gt => format!("(ite (> {a} {b}) 1 0)"),
                BinOp::Eq => format!("(ite (= {a} {b}) 1 0)"),
                BinOp::Mul => format!("(mod (* {a} {b}) {W})"),
                BinOp::Div => format!("(ite (= {b} 0) 0 (div {a} {b}))"),
                _ => return Err(unsupported_word(e)),
            }
        }
        Word::Sel { c, a, b } => format!("(ite (= {} 0) {} {})", w(c)?, w(b)?, w(a)?),
        _ => return Err(unsupported_word(e)),
    })
}

/// `e != 0` (`b`) or `e == 0` (`!b`), with comparison words read as their comparisons: exact, since
/// `iszero`, `eq`, `lt` and `gt` words are 0 or 1 and a word is never negative, so `e != 0` is
/// `e >= 1` and `e == 0` is `e <= 0`.
///
/// NOTE: Spacer diverges on the equation forms here and solves the inequality forms at once.
pub fn smt_fact(e: &Word, b: bool, env: &dyn Fn(&Word) -> String) -> Result<String, Unsupported> {
    let zero = Word::num(0);
    match e {
        Word::Un { op: UnOp::Iszero, a } => return smt_fact(a, !b, env),
        Word::Bin { op: BinOp::Eq, a, b: c } if wnorm(a) == zero || wnorm(c) == zero => {
            let x = if wnorm(a) == zero { c } else { a };
            return smt_fact(x, !b, env);
        }
        Word::Bin { op: op @ (BinOp::Eq | BinOp::Lt | BinOp::Gt), a, b: c } => {
            let (a, c) = (smt_word(a, env)?, smt_word(c, env)?);
            let rel = match op {
                BinOp::Eq => format!("(= {a} {c})"),
                BinOp::Lt => format!("(< {a} {c})"),
                _ => format!("(> {a} {c})"),
            };
            return Ok(if b { rel } else { format!("(not {rel})") });
        }
        _ => {}
    }
    let x = smt_word(e, env)?;
    Ok(if b { format!("(>= {x} 1)") } else { format!("(<= {x} 0)") })
}

/// A formula's SMT term.
pub fn smt_f(f: &Fm, env: &dyn Fn(&Word) -> String) -> Result<String, Unsupported> {
    let w = |e: &Word| smt_word(e, env);
    Ok(match f {
        Fm::Fact(e, b) => smt_fact(e, *b, env)?,
        Fm::Le(a, b) => format!("(<= {} {})", w(a)?, w(b)?),
        Fm::Lt(a, b) => format!("(< {} {})", w(a)?, w(b)?),
        Fm::Eq(a, b) => format!("(= {} {})", w(a)?, w(b)?),
        Fm::Lin(a, b, c, d) => format!("(= (+ {} {}) (+ {} {}))", w(a)?, w(d)?, w(b)?, w(c)?),
        Fm::Or(f, g) => format!("(or {} {})", smt_f(f, env)?, smt_f(g, env)?),
        Fm::Not(f) => format!("(not {})", smt_f(f, env)?),
    })
}

/// The z3 to run: `SOLAR_VERIFY_Z3`, else `z3` on `PATH`.
#[derive(Clone, Debug)]
pub struct Z3 {
    /// The program.
    pub program: String,
}

impl Default for Z3 {
    fn default() -> Self {
        Self { program: std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into()) }
    }
}

impl Z3 {
    /// Whether the program runs.
    pub fn available(&self) -> bool {
        Command::new(&self.program)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// z3's standard output on the SMT-LIB text, with a timeout in seconds; empty when it does not
    /// start (read as no answer).
    pub fn run(&self, text: &str, timeout: u32) -> String {
        let child = Command::new(&self.program)
            .arg("-in")
            .arg(format!("-T:{timeout}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return String::new() };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        child
            .wait_with_output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }
}

/// The first line of z3's answer.
pub fn first_line(out: &str) -> &str {
    out.trim().split('\n').next().unwrap_or("").trim_end_matches('\r')
}

/// An argument's or storage word's variable.
pub fn word_var(e: &Word) -> Result<String, Unsupported> {
    match e {
        Word::Arg { i } => Ok(format!("a{i}")),
        Word::Init { slot } => Ok(format!("s{slot}")),
        Word::Lit { .. } => Err(Unsupported("word lit".into())),
        Word::Un { .. } => Err(Unsupported("word un".into())),
        Word::Bin { .. } => Err(Unsupported("word bin".into())),
        Word::Sinit { .. } => Err(Unsupported("word sinit".into())),
        Word::Sel { .. } => Err(Unsupported("word sel".into())),
        Word::Hash { .. } => Err(Unsupported("word hash".into())),
        Word::Caller => Err(Unsupported("word caller".into())),
    }
}

fn var_env(e: &Word) -> String {
    // NOTE: only arguments and storage words reach the environment (smt_word handles the rest),
    // and word_var names both.
    word_var(e).unwrap_or_default()
}

/// One sequent as an SMT-LIB query (satisfiable exactly when it is invalid), with the words it
/// reads.
pub fn seq_smt(hyps: &[Fm], goal: Option<&Fm>) -> Result<(Vec<Word>, String), Unsupported> {
    let mut fs = hyps.to_vec();
    if let Some(g) = goal {
        fs.push(Fm::negate(g.clone()));
    }
    let ls = dedup(fs.iter().flat_map(Fm::leaves));
    let body = fs.iter().map(|f| smt_f(f, &var_env)).collect::<Result<Vec<_>, _>>()?;
    let mut lines = vec![];
    for l in &ls {
        let v = word_var(l)?;
        lines.push(format!("(declare-const {v} Int)"));
        lines.push(format!("(assert (and (<= 0 {v}) (< {v} {W})))"));
    }
    lines.extend(body.iter().map(|b| format!("(assert {b})")));
    lines.push("(check-sat)".into());
    lines.push("(get-model)".into());
    Ok((ls, lines.join("\n") + "\n"))
}

/// z3's verdict on one sequent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeqStatus {
    /// Valid (the query is unsatisfiable).
    Valid,
    /// Invalid, with the counterexample valuation of the words it reads.
    Invalid(Vec<(String, Z)>),
    /// No verdict, and why.
    Unknown(String),
}

impl SeqStatus {
    /// `valid`, `invalid` or `unknown`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Invalid(_) => "invalid",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// z3 on one sequent.
pub fn check_seq(z3: &Z3, hyps: &[Fm], goal: Option<&Fm>, timeout: u32) -> SeqStatus {
    let (ls, text) = match seq_smt(hyps, goal) {
        Ok(x) => x,
        Err(e) => return SeqStatus::Unknown(format!("unsupported: {e}")),
    };
    let out = z3.run(&text, timeout);
    match first_line(&out) {
        "unsat" => SeqStatus::Valid,
        "sat" => match parse_model_values(&out) {
            Ok(model) => SeqStatus::Invalid(
                ls.iter()
                    .map(|l| {
                        let v = word_var(l).unwrap_or_default();
                        let x = model.iter().find(|(k, _)| *k == v).map(|(_, x)| *x);
                        (v, x.unwrap_or(Z::ZERO))
                    })
                    .collect(),
            ),
            Err(e) => SeqStatus::Unknown(e.0),
        },
        _ => SeqStatus::Unknown(out.trim().chars().take(200).collect()),
    }
}

/// An S-expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sexp {
    /// A symbol or numeral.
    Atom(String),
    /// A list.
    List(Vec<Self>),
}

impl Sexp {
    /// The atom's text.
    pub fn atom(&self) -> Option<&str> {
        match self {
            Self::Atom(s) => Some(s),
            Self::List(_) => None,
        }
    }

    /// The list's items.
    pub fn list(&self) -> Option<&[Self]> {
        match self {
            Self::List(xs) => Some(xs),
            Self::Atom(_) => None,
        }
    }
}

impl std::fmt::Display for Sexp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Atom(s) => f.write_str(s),
            Self::List(xs) => {
                f.write_str("(")?;
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{x}")?;
                }
                f.write_str(")")
            }
        }
    }
}

fn tokens(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'(' | b')' => {
                out.push(&text[i..i + 1]);
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            b'|' if text[i + 1..].contains('|') => {
                let end = i + 1 + text[i + 1..].find('|').unwrap();
                out.push(&text[i..=end]);
                i = end + 1;
            }
            _ => {
                let start = i;
                while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'(' && b[i] != b')' {
                    i += 1;
                }
                out.push(&text[start..i]);
            }
        }
    }
    out
}

/// Every S-expression of the text (an unbalanced tail is dropped). Refuses a text with more than
/// [`crate::MAX_NODES`] tokens or lists nested deeper than [`crate::MAX_DEPTH`] (the reader
/// recurses once per level).
pub fn sexp_parse(text: &str) -> Result<Vec<Sexp>, Unsupported> {
    fn one(toks: &[&str], pos: &mut usize, depth: usize) -> Result<Option<Sexp>, Unsupported> {
        let Some(&tok) = toks.get(*pos) else { return Ok(None) };
        *pos += 1;
        if tok != "(" {
            return Ok(Some(Sexp::Atom(tok.to_string())));
        }
        if depth == crate::MAX_DEPTH {
            return Err(Unsupported(format!(
                "S-expression nested deeper than {} levels",
                crate::MAX_DEPTH
            )));
        }
        let mut out = vec![];
        loop {
            match toks.get(*pos) {
                None => return Ok(None),
                Some(&")") => break,
                Some(_) => match one(toks, pos, depth + 1)? {
                    Some(s) => out.push(s),
                    None => return Ok(None),
                },
            }
        }
        *pos += 1;
        Ok(Some(Sexp::List(out)))
    }
    let toks = tokens(text);
    if toks.len() > crate::MAX_NODES {
        return Err(Unsupported(format!("more than {} S-expression tokens", crate::MAX_NODES)));
    }
    let mut pos = 0;
    let mut res = vec![];
    while pos < toks.len() {
        match one(&toks, &mut pos, 0)? {
            Some(s) => res.push(s),
            None => break,
        }
    }
    Ok(res)
}

/// A numeral, possibly `(- n)`.
pub fn int_of(t: &Sexp) -> Result<Z, Unsupported> {
    match t {
        Sexp::Atom(s) => parse_z(s).ok_or_else(|| Unsupported(format!("not a numeral: {s}"))),
        Sexp::List(xs) if xs.len() == 2 && xs[0].atom() == Some("-") => Ok(-int_of(&xs[1])?),
        _ => Err(Unsupported(format!("not a numeral: {t}"))),
    }
}

/// A decimal integer with an optional sign.
pub fn parse_z(s: &str) -> Option<Z> {
    let (neg, digits) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let z = Z::from_dec_str(digits).ok()?;
    Some(if neg { -z } else { z })
}

/// The integer constants of a model, in its order.
pub fn parse_model_values(out: &str) -> Result<Vec<(String, Z)>, Unsupported> {
    let mut vals: Vec<(String, Z)> = vec![];
    for s in sexp_parse(out)? {
        let Some(xs) = s.list() else { continue };
        for d in xs {
            let Some(d) = d.list() else { continue };
            if d.len() == 5
                && d[0].atom() == Some("define-fun")
                && d[2].list().is_some_and(<[Sexp]>::is_empty)
                && d[3].atom() == Some("Int")
            {
                let name = d[1].to_string();
                let v = int_of(&d[4])?;
                match vals.iter_mut().find(|(k, _)| *k == name) {
                    Some(slot) => slot.1 = v,
                    None => vals.push((name, v)),
                }
            }
        }
    }
    Ok(vals)
}
