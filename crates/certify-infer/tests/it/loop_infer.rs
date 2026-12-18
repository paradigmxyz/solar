//! The loop invariant inference against the reports the inference it replaces gave on the same
//! leaves, and its unit cases.

// The fixtures are read whole, outside any source map.
#![allow(clippy::disallowed_methods)]

use alloy_primitives::U256;
use serde::Deserialize;
use serde_json::{Value, json};
use snapbox::{Data, assert_data_eq, str};
use solar_certify_infer::{
    MAX_DEPTH, MAX_NODES,
    invariant::{
        Engine, Fm, LoopRef, Options, Outcome, Target, all_seqs, annotation, bnorm, engine, fmt_f,
        halt_goals, halt_goals_w, hyp, infer, lean_f, lean_w, mir_candidate, parse_legacy_f, smt,
        translate, weval, while_candidate,
    },
    leaves::{Leaf, LoopLeaves, OByte, Out, Tree, WhileHeader, Word, json, word},
};
use solar_certify_schema::invariant::{BinOp, CandidateSource, UnOp};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/loop_infer/cases")
}

#[test]
fn a_counterexample_needs_a_different_observation() {
    let end = |writes| Tree::Halt { ok: true, out: vec![], writes, logs: 0 };
    let differs = |left, right| {
        let entry = [Leaf { facts: vec![], out: Out::Exit { tree: end(left) } }];
        engine::concrete_cex(&entry, &[], &end(right), &[vec![]]).is_some()
    };
    assert!(!differs(vec![], vec![(lit(0), lit(0))]));
    assert!(!differs(vec![(lit(1), lit(0)), (lit(1), lit(3))], vec![]));
    let two = vec![(lit(1), lit(2)), (lit(2), lit(3))];
    assert!(!differs(two.clone(), two.into_iter().rev().collect()));
    assert!(differs(vec![(lit(1), lit(3)), (lit(1), lit(0))], vec![]));
}

/// Whether z3 runs (`SOLAR_VERIFY_Z3`, else `z3`); the tests that need it skip without it,
/// unless `SOLAR_VERIFY_REQUIRE_Z3` is set, as in CI, where they fail instead.
fn have_z3() -> bool {
    let z3 = smt::Z3::default();
    let found = z3.available();
    assert!(
        found || std::env::var_os("SOLAR_VERIFY_REQUIRE_Z3").is_none(),
        "z3 not found and SOLAR_VERIFY_REQUIRE_Z3 is set"
    );
    found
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
    let case = Case::parse(&std::fs::read_to_string(dir.join("case.json")).unwrap()).unwrap();
    let mut opts = Options::default();
    if let Some(t) = &case.target {
        opts.target = Some(Target::parse(t).unwrap());
    }
    if let Some(es) = &case.engines {
        opts.engines = es.iter().map(|e| Engine::parse(e).unwrap()).collect();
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

/// Every recorded case: the same report (and candidate file) as the inference it replaces, up to
/// what z3 chooses ([`assert_same_up_to_z3`]).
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
        assert_same_up_to_z3(&text, &dir.join("expected_report.json"));
        if let Some(c) = out.candidate_json() {
            let text = serde_json::to_string_pretty(&c).unwrap() + "\n";
            assert_same_up_to_z3(&text, &dir.join("expected_candidate.json"));
        } else {
            assert!(!dir.join("expected_candidate.json").exists(), "{}", dir.display());
        }
    }
}

/// The positional leaves and the schema-style document read the same; the schema-style
/// document names the loop its leaves are about, and one that does not is refused.
#[test]
fn leaves_round_trip() {
    let l = transfer();
    assert_eq!((l.nargs, l.nhw, l.selector, l.r#loop), (1, 5, 4244640165, None));
    let l = LoopLeaves { r#loop: Some(2), ..l };
    let text = serde_json::to_string(&l).unwrap();
    assert!(text.contains(r#""loop":2"#), "{text}");
    assert_eq!(LoopLeaves::parse(&text).unwrap(), l);
    let unnamed = serde_json::to_string(&LoopLeaves { r#loop: None, ..l }).unwrap();
    assert_data_eq!(
        LoopLeaves::parse(&unnamed).unwrap_err().to_string(),
        str!["loop leaves: no loop: a loop_leaves document names the loop it is about"]
    );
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
    let sel = mir.selector;
    let mir = LoopLeaves {
        tree: Some(Target::ReturnsArg(0).tree()),
        tree_source: Some("erasure".into()),
        ..named(mir, "C.f", sel, 0)
    };
    let src = named(src, "C.f", sel, 0);
    // C.f's loop is its contract's only one.
    let at = LoopRef { function: "C.f".into(), selector: sel, r#loop: 0 };
    let c = while_candidate(&at, &src, &mir, &["i <= n".into()], &opts).unwrap();
    assert_eq!(c.source, CandidateSource::Annotation);
    let text = serde_json::to_string_pretty(&c).unwrap()
        + "
";
    assert_same_up_to_z3(&text, &fixtures().join("../loop_candidate_while.json"));
    let none = while_candidate(&at, &src, &mir, &["i <= m".into()], &opts).unwrap();
    assert_eq!(none.source, CandidateSource::Inferred);
}

/// `leaves` as the leaves of the loop `r#loop` of `function`, whose selector is `selector`.
fn named(leaves: LoopLeaves, function: &str, selector: u32, r#loop: u32) -> LoopLeaves {
    LoopLeaves { function: Some(function.into()), selector, r#loop: Some(r#loop), ..leaves }
}

/// The same leaves back no candidate for another loop of their function, nor for leaves that
/// name no loop: each candidate is about the loop its leaves name.
#[test]
fn a_candidate_refuses_leaves_of_another_loop() {
    let opts = Options::default();
    let leaves = named(transfer(), "C.f", 0x11, 0);
    let other = LoopRef { function: "C.f".into(), selector: 0x11, r#loop: 1 };
    assert_data_eq!(
        mir_candidate(&other, &leaves, &opts).unwrap_err().reason,
        str!["the MIR leaves are about C.f (0x00000011) loop 0, not C.f's (0x00000011) loop 1"]
    );
    assert_data_eq!(
        while_candidate(&other, &leaves, &leaves, &[], &opts).unwrap_err().reason,
        str!["the source leaves are about C.f (0x00000011) loop 0, not C.f's (0x00000011) loop 1"]
    );
    let at = LoopRef { function: "C.f".into(), selector: 0x11, r#loop: 0 };
    let unnamed = LoopLeaves { function: None, selector: 0x11, ..transfer() };
    assert_data_eq!(
        mir_candidate(&at, &unnamed, &opts).unwrap_err().reason,
        str![
            "the MIR leaves are about an unnamed function (0x00000011) loop (unnamed), not C.f's (0x00000011) loop 0"
        ]
    );
}

/// A while candidate pairs no function's source loop with another function's MIR loop.
#[test]
fn a_while_candidate_refuses_cross_function_leaves() {
    let opts = Options::default();
    let at = LoopRef { function: "C.f".into(), selector: 0x11, r#loop: 0 };
    let src = named(transfer(), "C.f", 0x11, 0);
    let mir = named(transfer(), "C.g", 0x11, 0);
    assert_data_eq!(
        while_candidate(&at, &src, &mir, &[], &opts).unwrap_err().reason,
        str!["the MIR leaves are about C.g (0x00000011) loop 0, not C.f's (0x00000011) loop 0"]
    );
    assert_data_eq!(
        while_candidate(&at, &mir, &src, &[], &opts).unwrap_err().reason,
        str!["the source leaves are about C.g (0x00000011) loop 0, not C.f's (0x00000011) loop 0"]
    );
}

/// Overloads share a label: leaves with the same function label and loop index but another
/// selector are another function's, and back no candidate, for either input.
#[test]
fn a_candidate_refuses_an_overload_s_leaves() {
    let opts = Options::default();
    let at = LoopRef { function: "C.f".into(), selector: 0x11, r#loop: 0 };
    let src = named(transfer(), "C.f", 0x11, 0);
    let mir = named(transfer(), "C.f", 0x22, 0);
    assert_data_eq!(
        while_candidate(&at, &src, &mir, &[], &opts).unwrap_err().reason,
        str!["the MIR leaves are about C.f (0x00000022) loop 0, not C.f's (0x00000011) loop 0"]
    );
    assert_data_eq!(
        while_candidate(&at, &mir, &src, &[], &opts).unwrap_err().reason,
        str!["the source leaves are about C.f (0x00000022) loop 0, not C.f's (0x00000011) loop 0"]
    );
    assert_data_eq!(
        mir_candidate(&at, &mir, &opts).unwrap_err().reason,
        str!["the MIR leaves are about C.f (0x00000022) loop 0, not C.f's (0x00000011) loop 0"]
    );
}

/// Asserts that `actual` is the document recorded at `path` up to what z3 chooses, and shows the
/// exact difference otherwise (blessing records the output itself).
///
/// The recorded documents come from `loop_infer.py`, which prints Spacer's interpretation and z3's
/// counterexamples as z3 gives them: on the transfer case z3 4.8.12 gives `x0 + 0 = x1 + x2` and
/// z3 4.15.4 gives `x1 + x2 = x0 + 0`, and the Python prints each as given, as the inference does.
/// What the inference decides itself (the candidates, the measure, the sequents, their count and
/// verdicts) does not depend on z3's choices, so only those choices are compared semantically:
/// the sides of `=` and `lin` and the operands of commutative operations in any order, the
/// conjuncts of an invariant and the hypotheses of a sequent as sets, and a sequent's
/// counterexample by its variables alone (`wrong_candidate_names_the_sequent` checks that one
/// refutes its sequent). A candidate's `I_lean` is the Lean rendering of its `I`, checked here, so
/// it is compared through `I`. The translation already gives each constant one form (strict
/// comparisons as non-strict ones by one, constants on one side), as the Python's does. A
/// document with a number past `u64`, which `Value` would round, is compared exactly.
fn assert_same_up_to_z3(actual: &str, path: &Path) {
    let expected = std::fs::read_to_string(path).unwrap();
    let (a, e): (Value, Value) =
        (serde_json::from_str(actual).unwrap(), serde_json::from_str(&expected).unwrap());
    // Both documents carry an `I_lean` or neither does, and each is the Lean rendering of its own
    // `I`: only then is comparing through `I` the same as comparing `I_lean`.
    assert_eq!(
        a.get("I_lean").is_some(),
        e.get("I_lean").is_some(),
        "{}: one document has I_lean and the other does not",
        path.display()
    );
    for (doc, which) in [(&a, "output"), (&e, "recording")] {
        check_lean(doc, which, path);
    }
    let canonical = |v: Value| exact_numbers(&v).then(|| up_to_z3(v));
    let (ca, ce) = (canonical(a), canonical(e));
    if ca.is_none() || ca != ce {
        assert_data_eq!(actual, Data::read_from(path, None).raw());
    }
}

/// Requires a document's `I_lean`, when it has one, to be a string that renders its `I` in Lean.
fn check_lean(doc: &Value, which: &str, path: &Path) {
    let Some(lean) = doc.get("I_lean") else { return };
    let Value::String(lean) = lean else {
        panic!("{}: the {which}'s I_lean is not a string: {lean}", path.display())
    };
    let Some(Value::Array(fs)) = doc.get("I") else {
        panic!("{}: the {which} has I_lean but no I", path.display())
    };
    let fs: Vec<_> = fs
        .iter()
        .map(|f| lean_f(&parse_legacy_f(&json::parse(&f.to_string()).unwrap()).unwrap()))
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(*lean, format!("[{}]", fs.join(", ")), "{}: the {which}'s I_lean", path.display());
}

/// Whether every number in `v` is an integer `Value` holds exactly.
fn exact_numbers(v: &Value) -> bool {
    match v {
        Value::Number(n) => !n.is_f64(),
        Value::Array(xs) => xs.iter().all(exact_numbers),
        Value::Object(m) => m.values().all(exact_numbers),
        _ => true,
    }
}

/// A report, candidate or invariant document in the form [`assert_same_up_to_z3`] compares.
fn up_to_z3(v: Value) -> Value {
    let sorted = |xs: Vec<Value>| {
        let mut xs: Vec<_> = xs.into_iter().map(up_to_z3).collect();
        xs.sort_by_cached_key(Value::to_string);
        Value::Array(xs)
    };
    let math = |xs: Vec<Value>| {
        let mut xs: Vec<_> = xs
            .into_iter()
            .map(|x| x.as_str().map_or(x.clone(), |s| canon_math(s).into()))
            .collect();
        xs.sort_by_cached_key(Value::to_string);
        Value::Array(xs)
    };
    let v = match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, x)| {
                    let x = match (k.as_str(), x) {
                        ("I" | "conjuncts", Value::Array(xs)) => sorted(xs),
                        ("I_math" | "hyps", Value::Array(xs)) => math(xs),
                        ("goal", Value::String(s)) => canon_math(&s).into(),
                        ("I_lean", Value::String(_)) => "checked by check_lean".into(),
                        ("failed", Value::Array(xs)) => Value::Array(
                            xs.into_iter()
                                .map(|mut f| {
                                    if let Some(Value::Object(c)) = f.get_mut("counterexample") {
                                        c.values_mut().for_each(|x| *x = Value::Null);
                                    }
                                    up_to_z3(f)
                                })
                                .collect(),
                        ),
                        (_, x) => up_to_z3(x),
                    };
                    (k, x)
                })
                .collect(),
        ),
        Value::Array(xs) => Value::Array(xs.into_iter().map(up_to_z3).collect()),
        v => v,
    };
    let pair = |a: &Value, b: &Value| {
        let mut ab = [a.clone(), b.clone()];
        ab.sort_by_cached_key(Value::to_string);
        ab
    };
    const COMMUTATIVE: [&str; 6] = ["add", "mul", "and", "or", "xor", "eq"];
    match v {
        // A positional formula or word: `lin` is `a + d = b + c`.
        Value::Array(xs) => match (xs.first().and_then(Value::as_str), xs.len()) {
            (Some("lin"), 5) => {
                let [l, r] = pair(&json!(pair(&xs[1], &xs[4])), &json!(pair(&xs[2], &xs[3])));
                json!(["lin", l[0], r[0], r[1], l[1]])
            }
            (Some("eq" | "or"), 3) => {
                json!([xs[0], pair(&xs[1], &xs[2])[0], pair(&xs[1], &xs[2])[1]])
            }
            (Some("bin"), 4) if COMMUTATIVE.contains(&xs[1].as_str().unwrap_or("")) => {
                let [a, b] = pair(&xs[2], &xs[3]);
                json!(["bin", xs[1], a, b])
            }
            _ => Value::Array(xs),
        },
        // A schema formula or word.
        Value::Object(m) if m.len() == 1 => {
            let (k, x) = m.iter().next().unwrap();
            match (k.as_str(), x) {
                ("lin", x) => {
                    let [l, r] =
                        pair(&json!(pair(&x["a"], &x["d"])), &json!(pair(&x["b"], &x["c"])));
                    json!({ "lin": { "a": l[0], "b": r[0], "c": r[1], "d": l[1] } })
                }
                ("eq", x) => {
                    let [a, b] = pair(&x["a"], &x["b"]);
                    json!({ "eq": { "a": a, "b": b } })
                }
                ("or", x) => {
                    let [f, g] = pair(&x["f"], &x["g"]);
                    json!({ "or": { "f": f, "g": g } })
                }
                ("bin", x) if COMMUTATIVE.contains(&x["op"].as_str().unwrap_or("")) => {
                    let [a, b] = pair(&x["a"], &x["b"]);
                    json!({ "bin": { "op": x["op"], "a": a, "b": b } })
                }
                _ => Value::Object(m),
            }
        }
        v => v,
    }
}

/// The parts of `s` between its occurrences of `sep` outside parentheses.
fn top_split<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let (b, mut out, mut depth, mut start, mut i) = (s.as_bytes(), vec![], 0i32, 0, 0);
    while i < b.len() {
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && b[i..].starts_with(sep.as_bytes()) {
            out.push(&s[start..i]);
            i += sep.len();
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&s[start..]);
    out
}

/// The inside of `t` when its first parenthesis closes at its end.
fn parenthesized(t: &str) -> Option<&str> {
    let inner = t.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0i32;
    for c in inner.bytes() {
        depth += match c {
            b'(' => 1,
            b')' => -1,
            _ => 0,
        };
        if depth < 0 {
            return None;
        }
    }
    Some(inner)
}

/// A formula as [`fmt_f`] writes it, with the sides of `=` (and the terms of each) and the operands
/// of `+`, `==` and `or` sorted.
fn canon_math(s: &str) -> String {
    if let Some(f) = s.strip_prefix("not (").and_then(|f| f.strip_suffix(')')) {
        return format!("not ({})", canon_math(f));
    }
    if let Some(inner) = parenthesized(s)
        && let [f, g] = top_split(inner, " or ")[..]
    {
        let mut fg = [canon_math(f), canon_math(g)];
        fg.sort();
        return format!("({})", fg.join(" or "));
    }
    let sum = |side: &str| {
        let mut ts: Vec<_> = top_split(side, " + ").into_iter().map(canon_term).collect();
        ts.sort();
        ts.join(" + ")
    };
    if let [l, r] = top_split(s, " = ")[..] {
        let mut sides = [sum(l), sum(r)];
        sides.sort();
        return sides.join(" = ");
    }
    for rel in [" <= ", " < ", " != ", " == "] {
        if let [l, r] = top_split(s, rel)[..] {
            return format!("{}{rel}{}", canon_term(l), canon_term(r));
        }
    }
    s.to_string()
}

/// A word as `fmt_w` writes it, with the operands of `+` and `==` sorted.
fn canon_term(t: &str) -> String {
    let Some(inner) = parenthesized(t) else { return t.to_string() };
    for sep in [" + ", " == ", " - ", " < ", " > "] {
        if let [a, b] = top_split(inner, sep)[..] {
            let mut ab = [canon_term(a), canon_term(b)];
            if matches!(sep, " + " | " == ") {
                ab.sort();
            }
            return format!("({})", ab.join(sep));
        }
    }
    t.to_string()
}

/// z3 4.8.12's and z3 4.15.4's transfer invariants compare equal, and a different one does not.
#[test]
fn reports_compare_up_to_z3() {
    let report = |i: Value, math: [&str; 2]| {
        up_to_z3(json!({ "I": i, "I_math": math, "engines": { "spacer": { "I_math": math } } }))
    };
    let le = json!(["le", ["arg", 2], ["arg", 0]]);
    let old = report(
        json!([["lin", ["arg", 0], ["arg", 1], ["arg", 2], ["lit", 0]], le]),
        ["x0 + 0 = x1 + x2", "x2 <= x0"],
    );
    let new = report(
        json!([le, ["lin", ["arg", 1], ["arg", 0], ["lit", 0], ["arg", 2]]]),
        ["x2 <= x0", "x1 + x2 = x0 + 0"],
    );
    let other = report(
        json!([["lin", ["arg", 0], ["arg", 1], ["arg", 2], ["lit", 1]], le]),
        ["x0 + 1 = x1 + x2", "x2 <= x0"],
    );
    assert_eq!(old, new);
    assert_ne!(old, other);
    assert_eq!(canon_math("(x2 + 1) <= ((x1 + 3) - 1)"), "(1 + x2) <= ((3 + x1) - 1)");
    assert_ne!(canon_math("x1 <= x2"), canon_math("x2 <= x1"));
}

/// The comparison refuses a recording whose `I_lean` is missing, not a string, or not the Lean
/// rendering of its `I`, whatever the output holds.
#[test]
fn recordings_need_their_lean_invariant() {
    let path = fixtures().join("count10/expected_candidate.json");
    let good = std::fs::read_to_string(&path).unwrap();
    let dir = std::env::temp_dir().join(format!("lean-recording-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let refuses = |edit: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&good).unwrap();
        edit(&mut v);
        let bad = dir.join("expected_candidate.json");
        std::fs::write(&bad, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        let output = good.clone();
        std::panic::catch_unwind(|| assert_same_up_to_z3(&output, &bad)).is_err()
    };
    assert!(refuses(&|v| v["I_lean"] = Value::Null));
    assert!(refuses(&|v| {
        v.as_object_mut().unwrap().remove("I_lean");
    }));
    assert!(refuses(&|v| v["I_lean"] = "[True]".into()));
    assert!(!refuses(&|_| {}));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A recorded case's options (its `case.json`): the target, when the leaves carry no tree, and the
/// engines, when not the default ones.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    engines: Option<Vec<String>>,
}

impl Case {
    /// The document as an object only: serde reads a struct from a JSON array by position too, so
    /// anything but an object is refused before the struct is read. The struct is read from the
    /// text itself, so a repeated key stays an error (`duplicate field`).
    fn parse(text: &str) -> serde_json::Result<Self> {
        if !text.trim_start().starts_with('{') {
            return Err(serde::de::Error::custom("case.json must be a JSON object"));
        }
        serde_json::from_str(text)
    }
}

/// `case.json` is an object of the known options only: an array, an unknown key or a wrong type is
/// refused, and an empty object is the defaults.
#[test]
fn case_documents_are_objects() {
    assert!(Case::parse("[null, null]").is_err());
    assert!(Case::parse(r#"["SRC", ["horn"]]"#).is_err());
    assert!(Case::parse(r#"{"target": "SRC", "extra": 1}"#).is_err());
    assert!(Case::parse(r#"{"engines": "horn"}"#).is_err());
    assert!(Case::parse(r#"{"target": "SRC", "target": "MIR"}"#).is_err());
    assert!(Case::parse(r#"{"engines": ["horn"], "engines": []}"#).is_err());
    assert!(Case::parse(r#"  "SRC""#).is_err());
    assert!(Case::parse("null").is_err());
    let c = Case::parse("{}").unwrap();
    assert!(c.target.is_none() && c.engines.is_none());
    let c = Case::parse(r#"{"engines": ["horn"]}"#).unwrap();
    assert_eq!(c.engines.as_deref(), Some(&["horn".to_string()][..]));
}
