//! Each directory under `tests/statement_fuel` holds one contract's `stages.json`, its first
//! lowered MIR and final EVM IR stage documents, and `expected.json`: the loop checker's route,
//! the iterations `tools/certify/certify.py`'s `loop_bound` read off the first lowered MIR, the
//! block fuel `fuel` took from them and the gas bound `generic.gas_need` gave, all from the Python
//! driver on the same export's Lean text. The published statement states that gas bound, so the
//! driver must give the same one. Bless with `SNAPSHOTS=overwrite` only for an intended change.
//!
//! The `verify_encode_*` sources (`crates/verify/tests/cases`) are the runs whose bound the Lean
//! side's probe took at the loop-free fuel (4 blocks, 2033221 gas for `encode_library_push`)
//! where the Python driver took the cut-point route's fixed fuel (12 blocks, 6099621 gas): their
//! copy loop runs twice.

use serde_json::json;
use snapbox::{Data, assert_data_eq};
use solar_certify_infer::{Contract, stage_fuel};
use solar_certify_schema::cert::AsmRoute;
use std::path::Path;

fn actual(dir: &Path) -> String {
    let c = Contract::read(dir).unwrap();
    let first = c.first_mir(dir).unwrap();
    let (iterations, fuel) = match stage_fuel::loop_bound(&first) {
        Ok(k) => (json!(k.to_string()), Some(c.statement_fuel(&first).unwrap())),
        Err(e) => (json!({ "unsupported": e.0 }), None),
    };
    let cert = c.asm_cert_at(fuel).unwrap();
    let route = match cert.route {
        AsmRoute::Loop => "loop",
        AsmRoute::Known => "known",
        r => unreachable!("infer_route gives no {r:?}"),
    };
    let out = json!({
        "route": route,
        "iterations": iterations,
        "fuel": fuel.map(|f| f.to_string()),
        "gas_bound": cert.gas_bound.map(|g| g.to_string()),
    });
    serde_json::to_string_pretty(&out).unwrap()
}

#[test]
#[allow(clippy::disallowed_methods)]
fn gas_bounds_match_the_python_drivers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/statement_fuel");
    let mut dirs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    for dir in dirs {
        assert_data_eq!(actual(&dir), Data::read_from(&dir.join("expected.json"), None).raw());
    }
}
