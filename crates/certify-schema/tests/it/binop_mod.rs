//! `BinOp.mod` in the loop tree words (`SolidCore/Refinement/Generic/Tree.lean`'s `BinOp`,
//! whose last constructor it is), against the golden document Lean's own certify writer writes
//! of every `BinOp` and three words that use `mod`: `binops` reads as [`BinOp`]s and `words`
//! as [`WExpr`]s.

use super::{examples, read};
use serde::{Deserialize, Serialize};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Int, Kind,
    invariant::{BinOp, Fact, WExpr},
    strict,
};

/// The golden document: every `BinOp` in constructor order, and words using `mod`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Golden {
    binops: Vec<BinOp>,
    words: Vec<WExpr>,
}

const GOLDEN: &str = "tests/lean/binop_mod.compact.json";

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The compact writer of the schema: keys sorted, no spaces, a trailing newline.
fn compact(golden: &Golden) -> String {
    let mut value = serde_json::to_value(golden).unwrap();
    solar_certify_schema::sort_keys(&mut value);
    serde_json::to_string(&value).unwrap() + "\n"
}

fn arg(i: u32) -> WExpr {
    WExpr::Arg { i }
}

fn lit(n: u32) -> WExpr {
    WExpr::Lit { n: Int::from(n) }
}

fn bin(op: BinOp, a: WExpr, b: WExpr) -> WExpr {
    WExpr::Bin { op, a: Box::new(a), b: Box::new(b) }
}

/// The golden file is Lean's, byte for byte: its `binops` are every `BinOp`, `mod` last, and its
/// `words` divRoundingUp's `add(div(x, y), gt(mod(x, y), 0))`, a constant divisor 0 and `mod`
/// nested in a select, with each `Nat` a decimal string as the schema writes an integer. It
/// reads as these types and writes back byte for byte.
#[test]
fn binop_mod_reads_as_lean_writes_it() {
    let text = String::from_utf8(read(GOLDEN)).unwrap();
    assert_eq!(
        sha256_hex(text.as_bytes()),
        "661ebf6972c2abab0975ea10c6e0f0a84935001ea46813d1c084a43cb4de48bd"
    );
    let golden: Golden = strict::from_str(&text).unwrap();
    assert_eq!(compact(&golden), text, "the golden words do not write back byte for byte");

    use BinOp::*;
    assert_eq!(golden.binops, [Add, Sub, Mul, Div, Lt, Gt, Eq, And, Or, Xor, Shl, Shr, Byte, Mod]);
    assert_eq!(serde_json::to_string(&Mod).unwrap(), r#""mod""#);
    let sel = WExpr::Sel {
        c: Box::new(arg(2)),
        a: Box::new(bin(Mod, WExpr::Init { slot: Int::from(3) }, arg(0))),
        b: Box::new(lit(7)),
    };
    assert_eq!(
        golden.words,
        [
            bin(Add, bin(Div, arg(0), arg(1)), bin(Gt, bin(Mod, arg(0), arg(1)), lit(0))),
            bin(Mod, arg(0), lit(0)),
            sel,
        ]
    );
    assert!(golden.words.iter().all(|w| w.uses(Mod)));
    assert!(!bin(Div, arg(0), arg(1)).uses(Mod));
}

/// `mod` is read only at 2.4: a 2.3 `loop_leaves` or `loop_candidate` that uses it is refused,
/// and one that does not reads as at 2.4; at 2.4 both read.
#[test]
fn binop_mod_reads_only_at_2_4() {
    let Document::LoopLeaves(mut leaves) = examples::example(Kind::LoopLeaves) else {
        unreachable!()
    };
    let Document::LoopCandidate(mut candidate) = examples::example(Kind::LoopCandidate) else {
        unreachable!()
    };
    let plain = [Document::from(leaves.clone()), Document::from(candidate.clone())];
    leaves.cases.push(vec![Fact { e: bin(BinOp::Mod, arg(0), lit(3)), b: true }]);
    candidate.invariant.measure = bin(BinOp::Mod, arg(0), lit(3));
    let with_mod = [Document::from(leaves), Document::from(candidate)];
    let at_2_3 = |d: &Document| {
        Envelope::new(d.clone()).to_json().replacen(
            &format!(r#""version": "{BASE_VERSION}""#),
            r#""version": "2.3""#,
            1,
        )
    };
    for (plain, with_mod) in plain.iter().zip(&with_mod) {
        let kind = plain.kind();
        assert_eq!(&Envelope::from_json(&at_2_3(plain)).unwrap().document, plain, "{kind}");
        let e = Envelope::from_json(&at_2_3(with_mod)).unwrap_err().to_string();
        assert!(
            e.contains(&format!(
                "a version 2.3 {kind} uses the word operation mod, which version 2.4 adds"
            )),
            "{kind}: {e}"
        );
        let now = Envelope::from_json(&Envelope::new(with_mod.clone()).to_json()).unwrap();
        assert_eq!(&now.document, with_mod, "{kind}");
    }
}
