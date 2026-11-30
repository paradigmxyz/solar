//! The loop invariant inference against the reports the inference it replaces gave on the same
//! leaves, and its unit cases.

// The fixtures are read whole, outside any source map.
#![allow(clippy::disallowed_methods)]

use alloy_primitives::U256;
use snapbox::{Data, assert_data_eq, str};
use solar_certify_infer::{
    MAX_DEPTH, MAX_NODES,
    invariant::{
        Engine, Fm, Options, Outcome, Target, all_seqs, annotation, bnorm, engine, fmt_f,
        halt_goals, halt_goals_w, hyp, infer, lean_f, lean_w, parse_legacy_f, smt, translate,
        weval, while_candidate,
    },
    leaves::{LoopLeaves, OByte, Out, Tree, WhileHeader, Word, json, word},
};
use solar_certify_schema::invariant::{BinOp, CandidateSource, UnOp};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/loop_infer/cases")
}

fn have_z3() -> bool {
    smt::Z3::default().available()
}

fn a(i: u32) -> Word {
    Word::arg(i)
}

fn lit(n: u64) -> Word {
    Word::num(n)
}

fn sub(x: Word, y: Word) -> Word {
    Word::bin(BinOp::Sub, x, y)
}

fn add(x: Word, y: Word) -> Word {
    Word::bin(BinOp::Add, x, y)
}

fn w() -> U256 {
    U256::MAX
}

fn transfer() -> LoopLeaves {
    let text = std::fs::read_to_string(fixtures().join("transfer/leaves.json")).unwrap();
    LoopLeaves::parse(&text).unwrap()
}

fn read_case(dir: &Path) -> (LoopLeaves, Options) {
    let leaves =
        LoopLeaves::parse(&std::fs::read_to_string(dir.join("leaves.json")).unwrap()).unwrap();
    let case: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("case.json")).unwrap()).unwrap();
    let mut opts = Options::default();
    if let Some(t) = case.get("target").and_then(|t| t.as_str()) {
        opts.target = Some(Target::parse(t).unwrap());
    }
    if let Some(es) = case.get("engines").and_then(|e| e.as_array()) {
        opts.engines = es.iter().map(|e| Engine::parse(e.as_str().unwrap()).unwrap()).collect();
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("candidate.json")) {
        let j = json::parse(&text).unwrap();
        let inv = match j.get("I") {
            Some(json::J::Arr(fs)) => fs.iter().map(|f| parse_legacy_f(f).unwrap()).collect(),
            _ => vec![],
        };
        opts.candidate = Some((inv, j.get("mu").map(|m| word(m).unwrap())));
    }
    (leaves, opts)
}

/// Every recorded case: the same report (and candidate file) as the inference it replaces.
#[test]
fn differential() {
    if !have_z3() {
        eprintln!("skipped: z3 not found (set SOLAR_VERIFY_Z3)");
        return;
    }
    let mut dirs: Vec<_> =
        std::fs::read_dir(fixtures()).unwrap().map(|e| e.unwrap().path()).collect();
    dirs.sort();
    assert!(dirs.len() >= 10);
    for dir in dirs {
        let (leaves, opts) = read_case(&dir);
        let out = infer(&leaves, &opts).unwrap();
        let mut rep = out.report.clone();
        rep.insert("exit", json::J::Num(out.code().to_string()));
        let text = serde_json::to_string_pretty(&rep).unwrap() + "\n";
        assert_data_eq!(text, Data::read_from(&dir.join("expected_report.json"), None).raw());
        if let Some(c) = out.candidate_json() {
            let text = serde_json::to_string_pretty(&c).unwrap() + "\n";
            assert_data_eq!(
                text,
                Data::read_from(&dir.join("expected_candidate.json"), None).raw()
            );
        } else {
            assert!(!dir.join("expected_candidate.json").exists(), "{}", dir.display());
        }
    }
}

/// The positional leaves and the schema-style document read the same.
#[test]
fn leaves_round_trip() {
    let l = transfer();
    assert_eq!((l.nargs, l.nhw, l.selector), (1, 5, 4244640165));
    let text = serde_json::to_string(&l).unwrap();
    assert_eq!(LoopLeaves::parse(&text).unwrap(), l);
    let big = r#"{"format":"loop leaves 1","sel":1,"n":0,"nhw":0,"cases":[],"le":[[[],["back",[["lit",115792089237316195423570985008687907853269984665640564039457584007913129639935]]]]],"li":[]}"#;
    let l = LoopLeaves::parse(big).unwrap();
    assert_eq!(l.entry[0].out, Out::Back { words: vec![Word::lit(U256::MAX)] });
}

/// A candidate's words past 2^64 are JSON numbers, as Python's `json` writes them, and read back.
#[test]
fn big_candidate_round_trips() {
    let two64 = Word::lit(U256::from(1u128 << 64));
    let inv = vec![Fm::Le(a(0), two64.clone()), Fm::Lin(a(0), a(1), a(2), lit_w())];
    let out = Outcome {
        report: Default::default(),
        found: Some((inv.clone(), lit_w())),
        source: Some("candidate".into()),
        log: vec![],
    };
    let c = out.candidate_json().unwrap();
    assert_data_eq!(
        format!("{}\n{}", c["I"], c["mu"]),
        str![[r#"
[["le",["arg",0],["lit",18446744073709551616]],["lin",["arg",0],["arg",1],["arg",2],["lit",115792089237316195423570985008687907853269984665640564039457584007913129639935]]]
["lit",115792089237316195423570985008687907853269984665640564039457584007913129639935]
"#]]
    );
    let j = json::parse(&serde_json::to_string_pretty(&c).unwrap()).unwrap();
    let json::J::Arr(fs) = &j["I"] else { panic!("no I: {j}") };
    assert_eq!(fs.iter().map(|f| parse_legacy_f(f).unwrap()).collect::<Vec<_>>(), inv);
    assert_eq!(word(&j["mu"]).unwrap(), lit_w());
    // Earlier builds wrote such words as strings: those still read.
    let old = json::parse(r#"["lit", "18446744073709551616"]"#).unwrap();
    assert_eq!(word(&old).unwrap(), two64);
}

fn lit_w() -> Word {
    Word::lit(w())
}

/// Leaves, words and formulas nested past the bound are refused rather than overflowing the
/// stack; serde_json's own limit bounds the schema documents.
#[test]
fn deep_json_is_refused() {
    let deep = |n: usize| "[".repeat(n) + "0" + &"]".repeat(n);
    assert_data_eq!(
        LoopLeaves::parse(&deep(10_000)).unwrap_err().to_string(),
        str!["loop leaves: nested deeper than 256 levels at byte 256"]
    );
    let wide = "[".to_string() + &"0,".repeat(MAX_NODES) + "0]";
    assert_data_eq!(
        LoopLeaves::parse(&wide).unwrap_err().to_string(),
        str!["loop leaves: more than 4194304 values at byte 8388607"]
    );
    // 205 levels: past serde_json's 128, within the bound.
    let un =
        r#"{"un": {"op": "not", "a": "#.repeat(100) + r#"{"lit": {"n": "1"}}"# + &"}}".repeat(100);
    let schema = format!(r#"{{"cases": [[{{"e": {un}, "b": true}}]]}}"#);
    assert_data_eq!(
        LoopLeaves::parse(&schema).unwrap_err().to_string(),
        str!["loop leaves: recursion limit exceeded at line 1 column 1612"]
    );
    // A word as deep as the bound reads, and one level more is refused, read or built.
    let not = |n: usize| r#"["un", "not", "#.repeat(n) + r#"["lit", 1]"# + &"]".repeat(n);
    assert!(word(&json::parse(&not(MAX_DEPTH - 1)).unwrap()).is_ok());
    assert_data_eq!(
        json::parse(&not(MAX_DEPTH)).unwrap_err(),
        str!["nested deeper than 256 levels at byte 3584"]
    );
    let mut j = json::J::Arr(vec![json::J::Str("lit".into()), json::J::Num("1".into())]);
    let mut f = json::J::Arr(vec![json::J::Str("fact".into()), j.clone(), json::J::Bool(true)]);
    for _ in 0..=MAX_DEPTH {
        let tag = |t: &str| json::J::Str(t.into());
        j = json::J::Arr(vec![tag("un"), tag("not"), j]);
        f = json::J::Arr(vec![tag("not"), f]);
    }
    assert_data_eq!(
        word(&j).unwrap_err().to_string(),
        str!["loop leaves: nested deeper than 256 levels"]
    );
    assert_data_eq!(
        parse_legacy_f(&f).unwrap_err().to_string(),
        str!["loop leaves: nested deeper than 256 levels"]
    );
}

/// z3 answers nested past the bound are refused rather than overflowing the stack, and so are
/// models whose lets or connectives make formulas past the bounds.
#[test]
fn deep_sexp_is_refused() {
    let deep = |n: usize| "(".repeat(n) + "x" + &")".repeat(n);
    assert!(smt::sexp_parse(&deep(MAX_DEPTH)).is_ok());
    assert_data_eq!(
        smt::sexp_parse(&deep(100_000)).unwrap_err().0,
        str!["S-expression nested deeper than 256 levels"]
    );
    assert_data_eq!(
        smt::parse_model_values(&format!("sat\n{}", deep(100_000))).unwrap_err().0,
        str!["S-expression nested deeper than 256 levels"]
    );
    let dropped = |body: &str| translate::translate(&model(body), 1, &[0, 1], &[]).1[0].1.clone();
    // Each let doubles the term: 2^40 nodes once substituted.
    let mut body = "(let ((a!0 x!0)) ".to_string();
    for i in 1..=40 {
        body += &format!("(let ((a!{i} (+ a!{p} a!{p}))) ", p = i - 1);
    }
    body += &format!("(<= a!40 x!1){}", ")".repeat(41));
    assert_data_eq!(
        dropped(&body),
        str!["the model has more than 4194304 nodes once its lets are substituted"]
    );
    // Each let adds two levels: 300 once substituted, from 152 written.
    let mut body = "(let ((a!0 x!0)) ".to_string();
    for i in 1..=150 {
        body += &format!("(let ((a!{i} (- (- a!{p})))) ", p = i - 1);
    }
    body += &format!("(<= a!150 x!1){}", ")".repeat(151));
    assert_data_eq!(
        dropped(&body),
        str!["the model nests deeper than 256 levels once its lets are substituted"]
    );
    // A disjunction nests one level per operand.
    let ors: String = (0..100_000).map(|k| format!(" (<= x!0 {k})")).collect();
    assert_data_eq!(dropped(&format!("(or{ors})")), str!["formula nested deeper than 256 levels"]);
}

/// A header writes its exit words as `exits`, and a header with the 1.x drafts' `exit` is refused.
#[test]
fn header_exit_words() {
    let h = WhileHeader { exits: vec![a(1), lit(10)], ..header() };
    let v = serde_json::to_value(&h).unwrap();
    assert!(v.get("exit").is_none());
    assert_eq!(v["exits"], serde_json::to_value(vec![a(1), lit(10)]).unwrap());
    assert_eq!(serde_json::from_value::<WhileHeader>(v.clone()).unwrap(), h);

    let mut old = v;
    old.as_object_mut().unwrap().remove("exits");
    old["exit"] = serde_json::to_value(a(1)).unwrap();
    assert!(serde_json::from_value::<WhileHeader>(old).is_err());
}

#[test]
fn eval_wraps_like_wexpr_eval() {
    assert_eq!(weval(&sub(lit(0), lit(1)), &[]).unwrap(), w());
    assert_eq!(weval(&add(Word::lit(w()), lit(1)), &[]).unwrap(), U256::ZERO);
    let e = Word::un(UnOp::Iszero, Word::bin(BinOp::Eq, a(1), lit(0)));
    assert_eq!(weval(&e, &[U256::from(5), U256::ZERO]).unwrap(), U256::ZERO);
    assert_eq!(weval(&a(7), &[U256::from(1), U256::from(2)]).unwrap(), U256::ZERO);
}

#[test]
fn norm_folds_constant_bytes() {
    assert_eq!(bnorm(&OByte::ByteOf { e: add(lit(1), lit(2)), i: 31 }), OByte::Lit { b: 3 });
    assert_eq!(bnorm(&OByte::ByteOf { e: a(0), i: 3 }), OByte::ByteOf { e: a(0), i: 3 });
}

#[test]
fn sub_replaces_header_words() {
    let hs = [sub(a(1), lit(1)), add(a(2), lit(1))];
    let f = Fm::Lin(a(0), a(1), a(2), lit(0));
    assert_eq!(f.sub(1, &hs), Fm::Lin(a(0), hs[0].clone(), hs[1].clone(), lit(0)));
}

#[test]
fn smt_word_is_exact() {
    let env = |e: &Word| match e {
        Word::Arg { i } => format!("v{i}"),
        _ => unreachable!(),
    };
    assert_eq!(
        smt::smt_word(&sub(a(1), lit(1)), &env).unwrap(),
        format!("(ite (>= v1 1) (- v1 1) (+ (- v1 1) {}))", smt::W)
    );
    // iszero(eq(x, 0)) != 0 is x != 0, i.e. x >= 1 over words.
    let e = Word::un(UnOp::Iszero, Word::bin(BinOp::Eq, a(1), lit(0)));
    assert_eq!(smt::smt_fact(&e, true, &env).unwrap(), "(>= v1 1)");
    assert_eq!(smt::smt_fact(&e, false, &env).unwrap(), "(<= v1 0)");
}

fn halt(t: &Tree) -> solar_certify_infer::invariant::Halt<'_> {
    solar_certify_infer::invariant::paths(t).remove(0).1
}

#[test]
fn word_outputs_give_word_goals() {
    let h = Target::ReturnsArg(2).tree();
    let t = Target::ReturnsArg(0).tree();
    assert_eq!(halt_goals(halt(&h), halt(&t)), None);
    let gs = solar_certify_infer::invariant::dedup(halt_goals_w(halt(&h), halt(&t)).unwrap());
    assert_eq!(gs, vec![Fm::Eq(a(2), a(0))]);
    let fail = Tree::Halt { ok: false, out: vec![], writes: vec![], logs: 0 };
    assert_eq!(
        halt_goals_w(halt(&fail), halt(&t)),
        Some(vec![solar_certify_infer::invariant::ffalse()])
    );
}

#[test]
fn hyp_slices_like_lean() {
    let s = [Fm::Le(a(2), a(0)), Fm::Le(a(3), lit(4))];
    let k = [Fm::Fact(a(1), true)];
    let g = Fm::Eq(a(1), a(2));
    assert_eq!(hyp(&s, &k, Some(&g)), vec![Fm::Le(a(2), a(0)), Fm::Fact(a(1), true)]);
}

#[test]
fn sequent_kinds() {
    let l = transfer();
    let inv = [Fm::Lin(a(0), a(1), a(2), lit(0))];
    let t = Target::ReturnsArg(0).tree();
    let mut kinds: Vec<String> = all_seqs(1, &[vec![]], &t, &l.entry, &l.iteration, &inv, &a(1))
        .into_iter()
        .map(|s| s.kind.split(':').next().unwrap().to_string())
        .collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds, ["cover", "decrease", "initiation", "preservation", "sufficiency"]);
}

#[test]
fn chc_shape() {
    let l = transfer();
    let c = engine::chc(&l.entry, &l.iteration, 1, 5, &Target::ReturnsArg(0).tree()).unwrap();
    assert_eq!(c.live, [0, 1]); // h2..h4 are read by no leaf
    assert_eq!(c.params, ["x0", "h0", "h1"]);
    assert!(c.text.contains("(Inv x0 x0 0)")); // init: a = n, b = 0
    assert!(c.text.contains("(>= h0 1)")); // the loop guard a != 0
    assert!(c.text.contains("(not (and (= h1 x0)))")); // the query: b == n at the exit
    assert_eq!(c.text.matches("(assert").count(), 3);
}

#[test]
fn exit_writes_are_read() {
    let t =
        Tree::Halt { ok: true, out: vec![], writes: vec![(lit(0), a(1)), (lit(1), a(2))], logs: 0 };
    assert!(engine::leaf_words(&Out::Exit { tree: t.clone() }).contains(&a(2)));
    let leaf = |out| solar_certify_infer::leaves::Leaf { facts: vec![], out };
    let li = [leaf(Out::Exit { tree: t }), leaf(Out::Back { words: vec![a(1), a(2)] })];
    assert_eq!(engine::live_header(&li.iter().collect::<Vec<_>>(), 1, 2), [0, 1]);
    let target = Tree::Halt {
        ok: true,
        out: vec![],
        writes: vec![(lit(0), a(0)), (lit(1), lit(0))],
        logs: 0,
    };
    let le = [leaf(Out::Back { words: vec![a(0), lit(0)] })];
    let c = engine::chc(&le, &li, 1, 2, &target).unwrap();
    assert!(c.text.contains("(declare-fun Inv (Int Int Int) Bool)"));
}

fn model(body: &str) -> translate::Model {
    translate::Model {
        formals: vec!["x!0".into(), "x!1".into(), "x!2".into()],
        body: smt::sexp_parse(body).unwrap().remove(0),
    }
}

#[test]
fn spacer_style_model() {
    let body = "(let ((a!1 (not (<= (+ x!0 (* (- 1) x!2)) (- 1)))) (a!2 (not (>= (+ x!0 (* (- 1) x!1) (* (- 1) x!2)) 1))) (a!3 (not (<= (+ x!0 (* (- 1) x!1) (* (- 1) x!2)) (- 1))))) (and a!1 a!2 a!3))";
    let (inv, dropped) = translate::translate(&model(body), 1, &[0, 1], &[]);
    assert!(dropped.is_empty());
    assert!(inv.contains(&Fm::Le(a(2), a(0))));
    let lin = Fm::Lin(a(0), a(1), a(2), lit(0));
    assert!(inv.contains(&lin));
    for (n0, h0) in [(U256::ZERO, U256::ZERO), (U256::from(5), U256::from(3)), (w(), w())] {
        let vals = [n0, h0, n0 - h0];
        assert!(inv.iter().all(|f| f.holds(&vals).unwrap()));
    }
    assert!(!lin.holds(&[U256::from(5), U256::from(3), U256::from(1)]).unwrap());
}

#[test]
fn equation_and_constants() {
    let (inv, _) = translate::translate(&model("(= x!0 (+ x!1 x!2 3))"), 1, &[0, 1], &[]);
    // x0 - x1 - x2 - 3 = 0 as x0 + 0 = x1 + (x2 + 3).
    assert_eq!(inv, [Fm::Lin(a(0), a(1), add(a(2), lit(3)), lit(0))]);
    assert!(inv[0].holds(&[U256::from(10), U256::from(4), U256::from(3)]).unwrap());
}

#[test]
fn trivial_word_bounds_drop() {
    let (inv, _) = translate::translate(&model("(and (>= x!1 0) (<= x!2 x!0))"), 1, &[0, 1], &[]);
    assert_eq!(inv, [Fm::Le(a(2), a(0))]);
}

#[test]
fn untranslatable_is_reported() {
    let (inv, dropped) =
        translate::translate(&model("(and (<= (* x!1 x!2) x!0) (<= x!2 x!0))"), 1, &[0, 1], &[]);
    assert_eq!(inv, [Fm::Le(a(2), a(0))]);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].1.contains("nonlinear"));
}

#[test]
fn lean_terms() {
    assert_eq!(
        lean_f(&Fm::Lin(a(0), a(1), a(2), lit(0))).unwrap(),
        "(F.lin (WExpr.arg 0) (WExpr.arg 1) (WExpr.arg 2) (WExpr.lit 0))"
    );
    assert_eq!(
        lean_w(&sub(a(1), lit(1))).unwrap(),
        "(WExpr.bin BinOp.sub (WExpr.arg 1) (WExpr.lit 1))"
    );
}

#[test]
fn bad_spec_has_a_trace() {
    let l = transfer();
    let t = Target::ReturnsArgPlus(0, U256::from(1)).tree();
    let cex =
        engine::concrete_cex(&l.entry, &l.iteration, &t, &[vec![U256::ZERO], vec![U256::from(3)]])
            .unwrap();
    assert_eq!(cex.call, [U256::ZERO]);
    assert_eq!(cex.mir.output, [0; 32]);
    assert_eq!(cex.property.output[31], 1);
}

#[test]
fn good_spec_has_none() {
    let l = transfer();
    let calls: Vec<Vec<U256>> = [0u64, 1, 3, 7].iter().map(|&v| vec![U256::from(v)]).collect();
    assert_eq!(
        engine::concrete_cex(&l.entry, &l.iteration, &Target::ReturnsArg(0).tree(), &calls),
        None
    );
}

#[test]
fn measure_candidates() {
    assert_eq!(engine::measure_cands(1, 5, &transfer().iteration)[0], a(1));
}

fn count10(t: Option<u64>) -> LoopLeaves {
    let dir = fixtures().join("count10_interval");
    let mut l =
        LoopLeaves::parse(&std::fs::read_to_string(dir.join("leaves.json")).unwrap()).unwrap();
    l.tree = t.map(|v| Tree::Halt {
        ok: true,
        out: (0..32).map(|i| OByte::ByteOf { e: lit(v), i }).collect(),
        writes: vec![],
        logs: 0,
    });
    l
}

#[test]
fn a_target_for_leaves_with_a_source_tree_is_refused() {
    let opts = Options { target: Some(Target::ReturnsArg(0)), ..Options::default() };
    let out = infer(&count10(Some(10)), &opts).unwrap();
    assert_eq!(out.code(), 2);
    assert!(out.report.get("refused").is_some());
}

#[test]
fn leaves_without_a_tree_need_a_target() {
    assert!(infer(&count10(None), &Options::default()).is_err());
}

#[test]
fn interval_candidates_bound_the_counter_by_the_exit_test() {
    let l = count10(Some(10));
    let c = engine::interval_cands(0, 1, &l.entry, &l.iteration, &[vec![]]).unwrap();
    assert!(c.contains(&Fm::Le(a(0), lit(10))));
    // A bound refuted by a concrete run of the leaves is not a candidate.
    assert!(!c.contains(&Fm::Le(a(0), lit(1))));
    let run = engine::run_leaves(&l.entry, &l.iteration, &[]).unwrap();
    assert_eq!(
        run.iter().map(|v| v[0]).collect::<Vec<_>>(),
        (0..11u64).map(U256::from).collect::<Vec<_>>()
    );
}

#[test]
fn no_answer_is_a_refusal_to_discover_not_a_refutation() {
    let opts = Options {
        z3: smt::Z3 { program: "/nonexistent/z3".into() },
        engines: vec![Engine::Spacer],
        ..Options::default()
    };
    let out = infer(&count10(Some(10)), &opts).unwrap();
    assert_eq!(out.code(), 2);
    assert_eq!(out.report["engines"]["spacer"]["verdict"], "undecided");
    assert_eq!(out.report["discovery"], "undecided");
}

#[test]
fn wrong_candidate_names_the_sequent() {
    if !have_z3() {
        return;
    }
    let l = transfer();
    let z3 = smt::Z3::default();
    let ctx = engine::Ctx {
        z3: &z3,
        n: 1,
        nhw: 5,
        cases: &l.cases,
        t: &Target::ReturnsArg(0).tree(),
        le: &l.entry,
        li: &l.iteration,
        log: vec![],
    };
    let (_, fails) = ctx.check_all(&[Fm::Le(a(2), a(1))], &a(1));
    let kinds: Vec<&str> = fails.iter().map(|f| f.kind.split(':').next().unwrap()).collect();
    assert_eq!(kinds, ["preservation", "sufficiency"]);
    let smt::SeqStatus::Invalid(cex) = &fails[0].status else { panic!("{:?}", fails[0].status) };
    let get = |k: &str| cex.iter().find(|(x, _)| x == k).unwrap().1;
    let (a1, a2) = (get("a1"), get("a2"));
    // The counterexample really breaks preservation: b <= a, a != 0, but b + 1 > a - 1.
    assert!(
        a2 <= a1
            && !a1.is_zero()
            && a2 + solar_certify_infer::invariant::Z::ONE
                > a1 - solar_certify_infer::invariant::Z::ONE
    );
    assert_eq!(fmt_f(&Fm::Le(a(2), a(1))), "x2 <= x1");
}

const SRC: &str = "contract C {
    function f(uint256 n) public pure returns (uint256) {
        uint256 i = 0;
        /// @custom:invariant i <= n
        /// @custom:decreases n - i
        while (i < n) { i++; }
        return i;
    }
}
";

fn header() -> WhileHeader {
    WhileHeader {
        names: vec!["i".into(), "n".into(), "_ret0".into()],
        params: vec!["n".into()],
        exits: vec![],
        steps: vec![add(a(1), lit(1)), a(2), a(3)],
        inits: vec![lit(0), a(0), lit(0)],
    }
}

#[test]
fn annotations_and_candidate() {
    let start = SRC.find("while").unwrap();
    let texts = annotation::loop_annotations(SRC.as_bytes(), start);
    assert_eq!(texts, ["i <= n"]);
    assert_eq!(
        annotation::annotated_candidate(&texts, 1, &header()).unwrap(),
        [Fm::Le(a(1), a(2)), Fm::Eq(a(2), a(0)), Fm::Eq(a(3), lit(0))]
    );
    let two = annotation::annotated_candidate(&["i > 3 && 2 == n".into()], 1, &header()).unwrap();
    assert_eq!(two[..2], [Fm::Lt(lit(3), a(1)), Fm::Eq(lit(2), a(2))]);
    for bad in ["i <= m", "i + 1 <= n", "i <= n || i == 0"] {
        assert_eq!(annotation::annotated_candidate(&[bad.into()], 1, &header()), None, "{bad}");
    }
    assert!(annotation::loop_annotations(SRC.as_bytes(), 0).is_empty());
}

/// The while route: the annotation checks, so the source invariant is the annotation's.
#[test]
fn while_route_candidate() {
    if !have_z3() {
        return;
    }
    let dir = fixtures().join("while_source");
    let src =
        LoopLeaves::parse(&std::fs::read_to_string(dir.join("leaves.json")).unwrap()).unwrap();
    let mir = transfer();
    let opts = Options { target: None, ..Options::default() };
    let mir = LoopLeaves {
        tree: Some(Target::ReturnsArg(0).tree()),
        tree_source: Some("erasure".into()),
        ..mir
    };
    let c = while_candidate("C.f", &src, &mir, &["i <= n".into()], &opts).unwrap();
    assert_eq!(c.source, CandidateSource::Annotation);
    let text = serde_json::to_string_pretty(&c).unwrap() + "\n";
    assert_data_eq!(
        text,
        Data::read_from(&fixtures().join("../loop_candidate_while.json"), None).raw()
    );
    let none = while_candidate("C.f", &src, &mir, &["i <= m".into()], &opts).unwrap();
    assert_eq!(none.source, CandidateSource::Inferred);
}
