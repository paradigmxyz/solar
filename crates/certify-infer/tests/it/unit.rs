//! The inference's behavior on the recursive example, on loops and on the checker's fragment.

use alloy_primitives::{U256, aliases::U512};
use snapbox::{assert_data_eq, file, str};
use solar_certify_infer::{
    Contract,
    asm::{self, Head},
    frames::infer_frames,
    fuel::{self, LoopBound},
};
use solar_certify_schema::{
    Body, Int, Word,
    cert::{FuelOutcome, Limit},
    stage::evm::{Block, Instr, MemoryOp, Op, Program},
};
use std::{collections::BTreeMap, path::Path};

fn fixture(name: &str) -> Contract {
    Contract::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name))
        .unwrap()
}

/// The cut points of the recursive example's function: its entry (block 1: return label, n) and
/// its resume point (block 4: the result over the caller's frame), each at most its frame's words
/// over the measure's bound.
fn rec_heads() -> BTreeMap<usize, Head> {
    BTreeMap::from([
        (1, Head { high: 986, need: 2, ty: vec![Some(true), Some(false)] }),
        (4, Head { high: 987, need: 3, ty: vec![Some(false), Some(true), Some(false)] }),
    ])
}

fn program(blocks: Vec<Vec<Instr>>) -> Program {
    Program {
        blocks: blocks
            .into_iter()
            .enumerate()
            .map(|(label, instrs)| Block { label: label as u32, instrs })
            .collect(),
    }
}

fn push(v: u64) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: Word::from_u64(v) } } }
}

fn stack(op: Op) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op } }
}

#[test]
fn without_heads_the_heights_do_not_settle() {
    let c = fixture("rec_cuts_RecSum");
    let e = asm::infer(&c.program, c.code(), false, None, &BTreeMap::new()).unwrap_err();
    assert!(e.to_string().contains("have no bound the assembly checker accepts"), "{e}");
}

#[test]
fn with_heads_the_resume_types_refuse() {
    let c = fixture("rec_cuts_RecSum");
    let e = asm::infer(&c.program, c.code(), false, None, &rec_heads()).unwrap_err();
    assert!(
        e.to_string().contains(
            "block 4 enters the recursive function's cut point at block 4 with 1 words typed \
             [some false], where it needs 3 typed [some false, some true, some false]"
        ),
        "{e}"
    );
}

#[test]
fn heads_leave_other_programs_alone() {
    let p = program(vec![vec![Instr::Stop]]);
    let i = asm::infer(&p, &[0x00], false, None, &BTreeMap::new()).unwrap();
    assert!(i.heads.is_empty());
    assert_eq!(i.maxs, [0]);
}

#[test]
fn recursive_frames() {
    let c = fixture("rec_cuts_RecSum");
    let (i, frames) = infer_frames(&c.program, c.code(), &rec_heads(), 1).unwrap();
    // The function's blocks: its entry, the point it resumes at and its base case; the panic
    // block it jumps to on overflow only reverts, so it needs no frame.
    assert_eq!(frames.blocks, [1, 4, 5]);
    // The outer call (label 3) keeps the selector word below the callee; the recursive call
    // (label 4) keeps the caller's return label and argument, the label first.
    assert_eq!(
        frames.calls,
        [(3, vec![Some(false)], None), (4, vec![Some(true), Some(false)], Some(0))]
    );
    // Where the outer call resumes, the result over the selector word it kept.
    assert_eq!(i.cert.needs[3], 2);
    assert_eq!(i.cert.types[3], [Some(false), Some(false)]);
    assert_eq!((i.maxs[1], i.maxs[4]), (986, 987));
    assert_data_eq!(
        frames.lean(),
        str![
            "{ blocks := [1, 4, 5], calls := [(3, [some false], none), (4, [some true, some false], some 0)] }"
        ]
    );
}

#[test]
fn a_return_through_every_label_names_the_cycle() {
    // With memory at any offset (the checker for dynamic memory), the program's only refusal is
    // its heights: every dynamic return goes to every return label.
    let c = fixture("abi-encode_large_fixed_array_abi_DynamicFixedArray");
    let e = asm::infer(&c.program, c.code(), true, None, &BTreeMap::new()).unwrap_err();
    assert_data_eq!(
        e.to_string(),
        str![
            "error: the stack heights of the final EVM IR have no bound the assembly checker accepts: the cycle bb4 -> bb6 -> bb3 -> bb4 gains stack words on every round; bb3 returns by a dynamic jump, which the checker sends to every return label, so a return re-enters an earlier call's return site higher"
        ]
    );
}

fn two_words(op: Op) -> Program {
    program(vec![vec![push(1), push(2), stack(op), stack(Op::Pop), Instr::Stop]])
}

#[test]
fn signed_operations_are_in_the_fragment() {
    for op in [Op::Sdiv, Op::Smod, Op::Signextend, Op::Sar, Op::Exp] {
        assert_eq!(asm::outside(&two_words(op.clone()), false), None, "{op:?}");
    }
}

#[test]
fn operations_without_a_rule_stay_outside() {
    for (op, name) in [
        (Op::Addmod, "addmod"),
        (Op::Mulmod, "mulmod"),
        (Op::Clz, "clz"),
        (Op::Returndatasize, "returndatasize"),
    ] {
        assert_eq!(asm::outside(&two_words(op), false), Some((0, format!("('stack', '{name}')"))));
    }
}

#[test]
fn conditional_dynamic_jump_is_in_the_fragment() {
    let p = program(vec![
        vec![push(1), Instr::PushLabel { target: 1 }, Instr::JumpiDyn, Instr::Stop],
        vec![Instr::Stop],
    ]);
    assert_eq!(asm::outside(&p, false), None);
}

fn jump(t: u32) -> Instr {
    Instr::Jump { target: t }
}

fn jumpi(t: u32) -> Instr {
    Instr::Jumpi { target: t }
}

#[test]
fn fuel_of_one_loop() {
    // bb0 -> bb2 (header); bb2 -> bb1 (body) or falls to bb3 (stop); bb1 -> bb2.
    let p = program(vec![vec![jump(2)], vec![jump(2)], vec![jumpi(1)], vec![Instr::Stop]]);
    let f = fuel::fuel(&p, U256::from(10)).unwrap();
    assert_eq!((f.header, f.body, f.entry, f.exit), (2, 2, 1, 2));
    assert_eq!(f.fuel.to::<u64>(), f.entry + 10 * f.body + f.exit);
}

#[test]
fn fuel_counts_a_revert_exit() {
    // The body can revert (bb3): the exit path through it is longer and counts.
    let p = program(vec![
        vec![jump(1)],
        vec![jumpi(2), Instr::Stop],
        vec![jumpi(3), jump(1)],
        vec![Instr::Revert],
    ]);
    let f = fuel::fuel(&p, U256::from(4)).unwrap();
    assert_eq!((f.header, f.body, f.exit), (1, 2, 3));
}

#[test]
fn fuel_takes_exactly_one_loop_with_one_header() {
    let err = |p: Program| fuel::fuel(&p, U256::from(1)).unwrap_err().to_string();
    assert!(err(program(vec![vec![Instr::Stop]])).contains("0 loops"));
    assert!(
        err(program(vec![vec![jumpi(0)], vec![jumpi(1)], vec![Instr::Stop]])).contains("2 loops")
    );
    // bb1 and bb2 form the loop, entered at both from bb0.
    let two_entries =
        program(vec![vec![jumpi(2), jump(1)], vec![jump(2)], vec![jumpi(1)], vec![Instr::Stop]]);
    assert!(err(two_entries).contains("2 entry blocks"));
}

#[test]
fn gas_splits_into_iterations_and_exit() {
    // gasBoundL c (E + M * B + X) = M * perIter + exit (Verify.Gas.FixedFuel.gasBoundL_eq).
    let (e, b, x, m, bmax, mem) = (1u64, 2, 3, 10, 22, 12);
    let item = solar_certify_infer::gas::ITEM;
    assert_eq!(
        item * ((e + m * b + x) * bmax) + mem,
        m * item * (b * bmax) + item * ((e + x) * bmax) + mem
    );
}

fn bound(limit: Limit, m: U256) -> LoopBound {
    LoopBound { function: "f".into(), selector: None, limit, iterations: m }
}

#[test]
fn literal_limit_is_bounded() {
    let c = fixture("fixed_fuel_bounded_SumTen");
    let m = U256::from(10);
    let b = bound(Limit::Literal(Int::from(10u8)), m);
    let doc = fuel::loop_fuel(&c.stage, &c.program, c.code(), &b);
    let FuelOutcome::Bounded(n) = &doc.outcome else { panic!("{:?}", doc.outcome) };
    // The numbers the inference this replaces gives the same contract.
    let nums = [&n.body, &n.exit, &n.entry, &n.fuel, &n.max_item_cost, &n.memory];
    assert_eq!((n.header, nums.map(Int::as_str)), (5, ["2", "3", "1", "24", "22", "6"]));
    assert_eq!((n.per_iteration_gas.as_str(), n.exit_gas.as_str()), ("972400", "1944806"));
    assert_eq!(n.gas.as_ref().map(Int::as_str), Some("11668806"));
    let line = fuel::verdict_line(&doc, m);
    assert_data_eq!(line.1, str!["BOUNDED 11668806: 10 iterations of at most 2 blocks, fuel 24"]);
    assert_eq!(line.0, 0);
    assert_data_eq!(
        doc.write(),
        file!["../fixtures/fixed_fuel_bounded_SumTen/loop_fuel.json"].raw()
    );
}

#[test]
fn word_limit_is_out_of_gas() {
    let c = fixture("fixed_fuel_word_limit_SumTo");
    let m = U256::MAX;
    let b = bound(Limit::Arg(0), m);
    let doc = fuel::loop_fuel(&c.stage, &c.program, c.code(), &b);
    let FuelOutcome::OutOfGas { numbers: n, why } = &doc.outcome else {
        panic!("{:?}", doc.outcome)
    };
    assert_eq!((n.per_iteration_gas.as_str(), n.exit_gas.as_str()), ("1281800", "2563606"));
    // The fuel is exact: E + (2^256 - 1) * B + X, not saturated at 2^64 - 1.
    let exact = U512::from(1u8) + U512::from(U256::MAX) * U512::from(2u8) + U512::from(3u8);
    assert_eq!(n.fuel.as_str(), exact.to_string());
    assert!(why.starts_with("the fixed bound "), "{why}");
    assert_data_eq!(
        fuel::verdict_line(&doc, m).1,
        str![
            "REJECTED: resource: out of gas: the fixed bound 148422299984391899293933288584136160286321466344418074985776731181343049572471246606 is at least 2^64 (115792089237316195423570985008687907853269984665640564039457584007913129639935 iterations, word limit, of at most 2 blocks)"
        ]
    );
    assert_data_eq!(
        doc.write(),
        file!["../fixtures/fixed_fuel_word_limit_SumTo/loop_fuel.json"].raw()
    );
}

#[test]
fn an_unsupported_loop_is_blocked() {
    let c = fixture("abi-encode_large_fixed_array_abi_DynamicFixedArray");
    let b = bound(Limit::Literal(Int::from(1u8)), U256::from(1));
    let doc = fuel::loop_fuel(&c.stage, &c.program, c.code(), &b);
    assert!(matches!(doc.outcome, FuelOutcome::Unsupported { .. }), "{:?}", doc.outcome);
    let (code, line) = fuel::verdict_line(&doc, U256::from(1));
    assert_eq!(code, 3);
    assert!(line.starts_with("BLOCKED: loop: "), "{line}");
}

fn rec_heads_doc() -> BTreeMap<usize, Head> {
    rec_heads()
}

/// Each route's document, with the route set explicitly.
#[test]
fn documents_by_route() {
    let counter = fixture("examples_counter_Counter");
    assert_data_eq!(
        counter.asm_cert().unwrap().write(),
        file!["../fixtures/examples_counter_Counter/asm_cert.json"].raw()
    );
    assert_data_eq!(
        counter.asm_cert_contexts().unwrap().write(),
        file!["../fixtures/examples_counter_Counter/asm_cert_contexts.json"].raw()
    );
    let gas = counter
        .asm_cert_contexts_gas(
            &solar_certify_infer::ctx::Skip::SliceFrom(2),
            Some(alloy_primitives::aliases::U512::from(10u8)),
        )
        .unwrap();
    assert_data_eq!(
        gas.write(),
        file!["../fixtures/examples_counter_Counter/asm_cert_contexts_gas.json"].raw()
    );
    let rec = fixture("rec_cuts_RecSum").asm_cert_recursive(&rec_heads_doc(), 1).unwrap();
    assert_data_eq!(
        rec.write(),
        file!["../fixtures/rec_cuts_RecSum/asm_cert_recursive.json"].raw()
    );
}
