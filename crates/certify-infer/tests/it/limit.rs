//! The loop's limit read off the final EVM IR against the inference it replaces: for each fixture
//! with `expected_limit.json`, the restricted fuel and the limit of every call recorded there.

use alloy_primitives::U256;
use serde_json::{Value, json};
use snapbox::{Data, assert_data_eq, str};
use solar_certify_infer::{
    Contract,
    limit::{self, EntryBound},
    sym::Facts,
};
use solar_certify_schema::{
    Body, Word,
    stage::{
        evm::{Block, Instr, MemoryOp, Op, Program},
        machine::Effect,
    },
};
use std::path::Path;

fn attempt<T>(r: Result<T, impl std::fmt::Display>, f: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "ok": f(v) }),
        Err(e) => json!({ "err": e.to_string() }),
    }
}

fn actual(dir: &Path, cases: &[Value]) -> String {
    let c = Contract::read(dir).unwrap();
    let out: Vec<Value> = cases
        .iter()
        .map(|case| {
            let sel = case["sel"].as_str().unwrap().trim_start_matches("0x");
            let sel = u32::from_str_radix(sel, 16).unwrap();
            let nargs = case["nargs"].as_u64().unwrap() as u32;
            let fuel = limit::restricted_fuel(&c.program, &Facts::call(sel, nargs));
            let mut out = json!({
                "sel": case["sel"],
                "nargs": nargs,
                "fuel": attempt(fuel.clone(), |f| json!({
                    "header": f.header.to_string(),
                    "B": f.body.to_string(),
                    "X": f.exit.to_string(),
                    "E": f.entry.to_string(),
                    "F": f.fuel.to_string(),
                })),
            });
            if let Ok(f) = fuel {
                let l = limit::loop_limit(&c.program, &f, sel, nargs);
                out["limit"] = attempt(l, |l| {
                    let value = match l.bound {
                        EntryBound::Arg(m) => m.to_string(),
                        EntryBound::Slot(n) | EntryBound::Const(n) => n.to_string(),
                    };
                    json!({ "shape": l.shape.to_string(), "bound": [l.bound.kind(), value] })
                });
            }
            out
        })
        .collect();
    serde_json::to_string_pretty(&out).unwrap() + "\n"
}

#[test]
#[allow(clippy::disallowed_methods)]
fn limits_match_the_recorded_ones() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut dirs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("expected_limit.json").exists())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    let mut differ = Vec::new();
    let mut runs = Vec::new();
    for dir in &dirs {
        let expected = std::fs::read_to_string(dir.join("expected_limit.json")).unwrap();
        let cases: Vec<Value> = serde_json::from_str(&expected).unwrap();
        let text = actual(dir, &cases);
        if text.trim_end() != expected.trim_end() {
            differ.push(dir.file_name().unwrap().to_string_lossy().into_owned());
        }
        runs.push((dir, text));
    }
    if !differ.is_empty() {
        eprintln!("limits differ for: {}", differ.join(", "));
    }
    for (dir, text) in runs {
        assert_data_eq!(text, Data::read_from(&dir.join("expected_limit.json"), None).raw());
    }
}

fn push(v: U256) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: Word(v) } } }
}

fn stack(op: Op) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op } }
}

fn effect(effect: Effect) -> Instr {
    Instr::Effect { effect, arity: 1 }
}

fn program(blocks: Vec<Vec<Instr>>) -> Program {
    let blocks = blocks.into_iter().enumerate();
    Program {
        blocks: blocks.map(|(label, instrs)| Block { label: label as u32, instrs }).collect(),
    }
}

/// `for (i = 0; i < n; i++)` with the header stack `[i, n]` and `n` pushed by `limit`.
fn up_loop(limit: Vec<Instr>) -> Program {
    let mut entry = limit;
    entry.extend([push(U256::ZERO), Instr::Jump { target: 1 }]);
    program(vec![
        entry,
        vec![
            stack(Op::Dup { index: 1 }),
            stack(Op::Dup { index: 1 }),
            stack(Op::Lt),
            Instr::Jumpi { target: 2 },
            Instr::Stop,
        ],
        vec![push(U256::from(1)), stack(Op::Add), Instr::Jump { target: 1 }],
    ])
}

fn limit_of(p: &Program, nargs: u32) -> Result<(String, EntryBound), String> {
    let f = limit::restricted_fuel(p, &Facts::call(1, nargs)).map_err(|e| e.to_string())?;
    assert_eq!((f.header, f.body, f.exit, f.entry), (1, 2, 2, 1));
    let l = limit::loop_limit(p, &f, 1, nargs).map_err(|e| e.to_string())?;
    Ok((l.shape.to_string(), l.bound))
}

#[test]
fn literal_limits_are_constant() {
    let up = up_loop(vec![push(U256::from(10))]);
    assert_eq!(limit_of(&up, 0), Ok(("up(k=0, j=1)".into(), EntryBound::Const(U256::from(10)))));
    // A counter that enters as -3 and steps up to zero: three iterations.
    let down = program(vec![
        vec![push(U256::MAX - U256::from(2)), Instr::Jump { target: 1 }],
        vec![stack(Op::Dup { index: 0 }), Instr::Jumpi { target: 2 }, Instr::Stop],
        vec![push(U256::from(1)), stack(Op::Add), Instr::Jump { target: 1 }],
    ]);
    assert_eq!(
        limit_of(&down, 0),
        Ok(("down(k=0, j=None)".into(), EntryBound::Const(U256::from(3))))
    );
}

#[test]
fn limits_read_from_the_call() {
    let arg = up_loop(vec![push(U256::from(36)), effect(Effect::Calldataload)]);
    assert_eq!(limit_of(&arg, 2), Ok(("up(k=0, j=1)".into(), EntryBound::Arg(1))));
    let slot = up_loop(vec![push(U256::from(7)), effect(Effect::Sload)]);
    assert_eq!(limit_of(&slot, 0), Ok(("up(k=0, j=1)".into(), EntryBound::Slot(U256::from(7)))));
}

#[test]
fn other_limits_are_refused_by_name() {
    // The second argument of a call with one.
    let arg = up_loop(vec![push(U256::from(36)), effect(Effect::Calldataload)]);
    assert_data_eq!(
        limit_of(&arg, 1).unwrap_err(),
        str![
            "no loop shape closes: up(k=0, j=1): the loop's limit enters the header as calldataWord call 36, not a call argument, an initial storage word or a literal; rotated(k=0, j=None): a rotated loop reaches its header without testing its counter word nonzero; rotated(k=1, j=None): an iteration returns to the header without stepping the counter by one"
        ]
    );
}

/// The `loop_fuel` document of one function's loop, its bound read off the final EVM IR: the
/// limit is the call's argument, so `M` is a word's range and the bound is out of gas.
#[test]
fn a_call_s_loop_fuel() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/while_route_CountUp");
    let c = Contract::read(&dir).unwrap();
    let doc = limit::call_loop_fuel(&c.stage, &c.program, c.code(), "CountUp.f", 0x3b3546c8, 1);
    let (code, line) = solar_certify_infer::fuel::verdict_line(&doc, U256::MAX);
    assert_eq!(code, 1, "{line}");
    assert_data_eq!(doc.write(), Data::read_from(&dir.join("loop_fuel.json"), None).raw());
}

/// Runs `f` on a thread with a main thread's 8 MB stack.
fn on_an_8mb_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap()
}

/// `PUSH 1`, `n` `ISZERO`s and a jump on the result to a block that stops.
fn iszero_chain(n: usize) -> Program {
    let mut entry = vec![push(U256::from(1))];
    entry.extend((0..n).map(|_| stack(Op::Iszero)));
    entry.extend([Instr::Jumpi { target: 1 }, Instr::Stop]);
    program(vec![entry, vec![Instr::Stop]])
}

/// A word nested past `MAX_DEPTH`, or spanning more than `MAX_NODES` nodes as a tree, is refused by
/// name, not built and then evaluated: `PUSH 1` and 4000 `ISZERO`s, or 22 doublings (`DUP1 ADD`).
#[test]
fn deep_words_are_refused() {
    let doubled = {
        let mut entry = vec![push(U256::from(1))];
        for _ in 0..22 {
            entry.extend([stack(Op::Dup { index: 0 }), stack(Op::Add)]);
        }
        entry.extend([Instr::Jumpi { target: 1 }, Instr::Stop]);
        program(vec![entry, vec![Instr::Stop]])
    };
    let r = on_an_8mb_stack(move || {
        [iszero_chain(200), iszero_chain(4000), doubled]
            .iter()
            .map(|p| limit::restricted_fuel(p, &Facts::call(1, 0)).unwrap_err().to_string())
            .collect::<Vec<_>>()
            .join(
                "
",
            )
    });
    assert_data_eq!(
        r,
        str![[r#"
calls of selector 0x1 reach 0 loop headers; the restriction takes exactly one
a symbolic word nests deeper than 256 operations
a symbolic word has more than 4194304 nodes
"#]]
    );
}

/// A counted loop at the end of an entry path of `n` jumps.
fn long_entry(n: usize) -> Program {
    let h = n + 1;
    let mut blocks = vec![vec![push(U256::from(10)), push(U256::ZERO), Instr::Jump { target: 1 }]];
    blocks.extend((1..=n).map(|b| vec![Instr::Jump { target: b as u32 + 1 }]));
    blocks.push(vec![
        stack(Op::Dup { index: 1 }),
        stack(Op::Dup { index: 1 }),
        stack(Op::Lt),
        Instr::Jumpi { target: h as u32 + 1 },
        Instr::Stop,
    ]);
    blocks.push(vec![push(U256::from(1)), stack(Op::Add), Instr::Jump { target: h as u32 }]);
    program(blocks)
}

/// The walks over the control flow (the restriction's exploration, the entry scan and the walks
/// over every path) take an entry path far longer than a thread's stack would hold as recursion.
#[test]
fn long_entry_paths_are_walked() {
    let n = 20_000;
    let r = on_an_8mb_stack(move || {
        let p = long_entry(n);
        let f = limit::restricted_fuel(&p, &Facts::call(1, 0)).unwrap();
        let l = limit::loop_limit(&p, &f, 1, 0).unwrap();
        ((f.header, f.body, f.exit, f.entry), l.shape.to_string(), l.bound)
    });
    assert_eq!(
        r,
        ((n + 1, 2, 2, n as u64 + 1), "up(k=0, j=1)".into(), EntryBound::Const(U256::from(10)))
    );
}
