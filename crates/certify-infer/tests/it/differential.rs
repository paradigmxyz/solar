//! Each directory under `tests/fixtures` holds one contract's `stages.json`, its final EVM IR
//! stage document and `expected.json`: the route and certificate of the loop checker, the
//! certificate of the checker for dynamic memory, whether the program is outside either fragment
//! and the fixed fuel of its loop at ten iterations. Bless with `SNAPSHOTS=overwrite`.

use alloy_primitives::U256;
use serde_json::{Value, json};
use snapbox::{Data, assert_data_eq};
use solar_certify_infer::{Contract, Inferred, asm, fuel};
use solar_certify_schema::cert::AsmRoute;
use std::{collections::BTreeMap, path::Path};

fn s(v: impl ToString) -> Value {
    Value::String(v.to_string())
}

fn cert(i: &Inferred) -> Value {
    let c = &i.cert;
    let nums = |v: &mut dyn Iterator<Item = String>| Value::Array(v.map(Value::String).collect());
    let mut out = json!({
        "offsets": nums(&mut c.offsets.iter().map(ToString::to_string)),
        "needs": nums(&mut c.needs.iter().map(ToString::to_string)),
        "top": s(i.top),
        "turned": nums(&mut c.turned.iter().map(ToString::to_string)),
        "costs": nums(&mut c.costs.iter().map(ToString::to_string)),
        "types": c.types,
        "rets": nums(&mut c.rets.iter().map(ToString::to_string)),
        "env": c.env,
        "reads": c.reads,
        "maxs": nums(&mut i.maxs.iter().map(ToString::to_string)),
    });
    if let Some(k) = &i.knowns {
        out["knowns"] = k
            .iter()
            .map(|ws| ws.iter().map(|w| w.map(s).unwrap_or(Value::Null)).collect::<Vec<_>>())
            .collect::<Vec<_>>()
            .into();
    }
    out
}

fn attempt<T, E: std::fmt::Display>(r: Result<T, E>, f: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "ok": f(v) }),
        Err(e) => json!({ "err": e.to_string() }),
    }
}

fn actual(dir: &Path) -> String {
    let c = Contract::read(dir).unwrap();
    let (p, code) = (&c.program, c.code());
    let route = attempt(asm::infer_route(p, code), |(r, i)| {
        let r = match r {
            AsmRoute::Loop => "loop",
            AsmRoute::Known => "known",
            r => unreachable!("infer_route gives no {r:?}"),
        };
        json!({ "route": r, "cert": cert(&i) })
    });
    let mut bail = Vec::new();
    let dyn_ = asm::infer(p, code, true, Some(&mut bail), &BTreeMap::new());
    let dyn_ = attempt(
        dyn_,
        |i| json!({ "cert": cert(&i), "bail": bail.iter().map(s).collect::<Vec<_>>() }),
    );
    let fuel10 = attempt(
        fuel::fuel(p, U256::from(10)),
        |f| json!({ "header": s(f.header), "B": s(f.body), "X": s(f.exit), "E": s(f.entry), "F": s(f.fuel) }),
    );
    let out = json!({
        "stage": c.stage,
        "outside": asm::outside(p, false).is_some(),
        "outside_dyn": asm::outside(p, true).is_some(),
        "route": route,
        "dyn": dyn_,
        "fuel10": fuel10,
    });
    serde_json::to_string_pretty(&out).unwrap()
}

#[test]
#[allow(clippy::disallowed_methods)]
fn certificates_match_the_recorded_ones() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut dirs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    let mut differ = Vec::new();
    let mut runs = Vec::new();
    for dir in &dirs {
        let text = actual(dir);
        let expected = std::fs::read_to_string(dir.join("expected.json")).unwrap_or_default();
        if text.trim_end() != expected.trim_end() {
            differ.push(dir.file_name().unwrap().to_string_lossy().into_owned());
        }
        runs.push((dir, text));
    }
    if !differ.is_empty() {
        eprintln!("certificates differ for: {}", differ.join(", "));
    }
    for (dir, text) in runs {
        assert_data_eq!(text, Data::read_from(&dir.join("expected.json"), None).raw());
    }
}
