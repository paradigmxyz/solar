//! Export independently parsed compiler IR for translation validation.

use serde_json::json;

mod evm_model;
mod mir_model;

fn main() {
    let model = match std::env::args().nth(1).as_deref() {
        Some("--mir-model") => mir_model::export(),
        Some("--evm-model") => evm_model::export(),
        _ => {
            eprintln!("usage: solar-tv-replay --mir-model|--evm-model");
            std::process::exit(2);
        }
    };
    let output = match model {
        Ok(model) => json!({"version": 1, "status": "ok", "model": model}),
        Err(reason) => json!({"version": 1, "status": "unsupported", "reason": reason}),
    };
    println!("{output}");
}
