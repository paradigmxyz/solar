//! Each fixture's `expected_ctx.json`: the certificate of the checker with contexts, and the gas
//! certificate of the checker with contexts and gas with no block skipped and with every block but
//! the dispatcher and those block 2 reaches skipped, with its bound at ten blocks of fuel. Bless
//! with `SNAPSHOTS=overwrite`.

use alloy_primitives::aliases::U512;
use serde_json::{Value, json};
use snapbox::{Data, assert_data_eq};
use solar_certify_infer::{
    Contract,
    ctx::{CtxCert, CtxGas, Skip, ctx_gas, infer_ctx},
};
use std::path::Path;

fn s(v: impl ToString) -> Value {
    Value::String(v.to_string())
}

fn ss<T: std::fmt::Display>(v: &[T]) -> Value {
    v.iter().map(|x| s(x)).collect::<Vec<_>>().into()
}

fn attempt<T, E: std::fmt::Display>(r: Result<T, E>, f: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "ok": f(v) }),
        Err(e) => json!({ "err": e.to_string() }),
    }
}

fn cert(c: &CtxCert) -> Value {
    let ctxs: Vec<Value> = c
        .ctxs
        .iter()
        .map(|row| {
            row.iter()
                .map(|x| {
                    let labs: Vec<Value> = x
                        .labs
                        .iter()
                        .map(|l| l.as_ref().map_or(Value::Null, |l| ss(l)))
                        .collect();
                    let succ: Vec<Value> = x.succ.iter().map(|(t, j)| json!([s(t), s(j)])).collect();
                    json!({
                        "need": s(x.need),
                        "max": s(x.max),
                        "types": x.types,
                        "labs": labs,
                        "succ": succ,
                        "rets": ss(&x.rets),
                    })
                })
                .collect::<Vec<_>>()
                .into()
        })
        .collect();
    json!({
        "offsets": ss(&c.offsets),
        "turned": ss(&c.turned),
        "costs": ss(&c.costs),
        "rets": ss(&c.rets),
        "env": c.env,
        "reads": c.reads,
        "calls": c.calls,
        "ctxs": ctxs,
    })
}

fn gas(g: CtxGas) -> Value {
    json!({
        "top": s(g.top),
        "env": g.env,
        "reads": g.reads,
        "costs": ss(&g.cert.costs),
        "F": ss(&g.skipped),
        "notes": g.notes,
        "bound10": s(g.gas_bound(U512::from(10u8))),
    })
}

fn actual(dir: &Path) -> String {
    let c = Contract::read(dir).unwrap();
    let (p, code) = (&c.program, c.code());
    let out = json!({
        "ctx": attempt(infer_ctx(p, code), |c| cert(&c)),
        "ctxgas": attempt(ctx_gas(p, code, &Skip::Blocks(Vec::new())), gas),
        "ctxgas_slice2": attempt(ctx_gas(p, code, &Skip::SliceFrom(2)), gas),
    });
    serde_json::to_string_pretty(&out).unwrap()
}

#[test]
#[allow(clippy::disallowed_methods)]
fn context_certificates_match_the_recorded_ones() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut dirs: Vec<_> =
        std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    let mut differ = Vec::new();
    let mut runs = Vec::new();
    for dir in &dirs {
        let text = actual(dir);
        let expected = std::fs::read_to_string(dir.join("expected_ctx.json")).unwrap_or_default();
        if text.trim_end() != expected.trim_end() {
            differ.push(dir.file_name().unwrap().to_string_lossy().into_owned());
        }
        runs.push((dir, text));
    }
    if !differ.is_empty() {
        eprintln!("context certificates differ for: {}", differ.join(", "));
    }
    for (dir, text) in runs {
        assert_data_eq!(text, Data::read_from(&dir.join("expected_ctx.json"), None).raw());
    }
}
