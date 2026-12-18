//! Supply data to the translation proof builder. The caller supplies the solver, not the
//! program under review. A candidate concerns the exact bytes of one cut, not a function name.
//! The checker regenerates and proves every obligation. A failed search cannot refute a program.

use crate::{Error, Result, util};
use serde_json::json;
use solar_certify_infer::{
    invariant::{Options, infer, smt::Z3},
    leaves::LoopLeaves,
};
use std::{
    io::{Read, Write},
    path::Path,
};

const MAX_REQUEST: u64 = 4 * 1024 * 1024;

fn request(input: impl Read) -> Result<(LoopLeaves, String)> {
    let mut data = String::new();
    input
        .take(MAX_REQUEST + 1)
        .read_to_string(&mut data)
        .map_err(|e| Error::io("reading the loop query", e))?;
    if data.len() as u64 > MAX_REQUEST {
        return Err(Error::refused("loop query larger than 4 MiB"));
    }
    let leaves: LoopLeaves = serde_json::from_str(&data)
        .map_err(|e| Error::refused(format!("invalid loop query: {e}")))?;
    if leaves.nargs > 128 || leaves.nhw > 256 || leaves.entry.len() + leaves.iteration.len() > 256 {
        return Err(Error::refused("loop query outside the inference budget"));
    }
    if leaves.tree.is_none() || leaves.entry.is_empty() || leaves.iteration.is_empty() {
        return Err(Error::refused("expected entry, iteration and target tree"));
    }
    Ok((leaves, util::sha256_hex(data.as_bytes())))
}

pub(crate) fn suggest(z3: &Path, input: impl Read, output: &mut impl Write) -> Result<i32> {
    let (leaves, query) = request(input)?;
    let path = z3.canonicalize().map_err(|e| Error::io("locating z3", e))?;
    if !path.is_file() {
        return Err(Error::refused("expected a z3 executable"));
    }
    let solver = util::sha256_file(&path)?;
    let opts = Options {
        z3: Z3 {
            program: path.to_str().ok_or_else(|| Error::refused("non-UTF-8 z3 path"))?.into(),
        },
        timeout: 10,
        ..Options::default()
    };
    if !opts.z3.available() {
        return Err(Error::refused("cannot run z3"));
    }
    let found = infer(&leaves, &opts).map_err(|e| Error::refused(e.to_string()))?;
    let Some(invariant) = found.invariant() else {
        if let Some(trace) = found.report.get("counterexample") {
            return Err(Error::refused(format!("concrete loop-leaf counterexample: {trace}")));
        }
        return Err(Error::refused("no invariant found; search inconclusive"));
    };
    if util::sha256_file(&path)? != solver {
        return Err(Error::refused("solver changed during search"));
    }
    let exe = std::env::current_exe().map_err(|e| Error::io("finding solar-certify", e))?;
    let reply = json!({
        "proposer": util::sha256_file(&exe)?,
        "query": query,
        "solver": solver,
        "engine": found.source,
        "invariant": invariant,
    });
    writeln!(output, "{reply}").map_err(|e| Error::io("writing the candidate", e))?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_goal_is_not_an_inference_request() {
        let wire = br#"{"selector":5,"nargs":1,"nhw":1,"cases":[],"entry":[],"iteration":[]}"#;
        snapbox::assert_data_eq!(
            request(&wire[..]).unwrap_err().to_string(),
            snapbox::str![["expected entry, iteration and target tree"]]
        );
    }

    #[test]
    fn reject_large_headers_before_allocating_words() {
        let wire =
            br#"{"selector":5,"nargs":1,"nhw":4294967295,"cases":[],"entry":[],"iteration":[]}"#;
        snapbox::assert_data_eq!(
            request(&wire[..]).unwrap_err().to_string(),
            snapbox::str![["loop query outside the inference budget"]]
        );
    }
}
