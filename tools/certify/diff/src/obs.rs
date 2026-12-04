//! One call and what it shows outside the callee, as the published statement defines them
//! (solidity-lean's SolidCore/Refinement/Statement.lean): the call data, the call value and the
//! callee's storage before the call; whether it returned, its return or revert data, its logs
//! (none when it failed) and the callee's storage after it (its initial storage when it failed).

use alloy_primitives::U256;
use std::{collections::BTreeMap, fmt::Write as _};

/// One external call to the fixed callee.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The account sending the call.
    pub caller: u64,
    /// The call data.
    pub data: Vec<u8>,
    /// The call value.
    pub value: U256,
    /// The callee's storage before the call, as (slot, value) pairs; a later pair wins.
    pub storage: Vec<(U256, U256)>,
}

impl Call {
    /// The initial storage as a map without zero slots.
    pub fn storage_map(&self) -> BTreeMap<U256, U256> {
        let mut m = BTreeMap::new();
        for (k, v) in &self.storage {
            m.insert(*k, *v);
        }
        m.retain(|_, v| !v.is_zero());
        m
    }
}

/// What a call shows outside the callee.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obs {
    /// Whether the call returned (rather than reverted or halted).
    pub success: bool,
    /// Its return data, or its revert data.
    pub output: Vec<u8>,
    /// Its logs as (topics, data); empty when it failed.
    pub logs: Vec<(Vec<U256>, Vec<u8>)>,
    /// The callee's storage after the call, without zero slots.
    pub storage: BTreeMap<U256, U256>,
}

/// The result of one leg on one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The leg finished with this observable.
    Done(Obs),
    /// SolidCore gave no result (`Source.run` is `none`: fuel, an unsupported construct or a
    /// reverting constructor). On a valid call this refutes the published statement.
    NoResult,
    /// The EVM stopped on a resource limit: out of gas, or past 1024 stack items or call frames.
    /// The statement lets the bytecode fail that way below its gas bound, so the leg is not
    /// compared on this call.
    Resource(String),
}

/// Lowercase hex without a prefix.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Parses hex digits (either case), with or without 0x. Anything else, a sign or whitespace
/// included, is refused before any slicing, so no input panics.
pub fn unhex(s: &str) -> Result<Vec<u8>, String> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    if let Some(bad) = s.chars().find(|c| !c.is_ascii_hexdigit()) {
        return Err(format!("not a hex digit: {bad:?}"));
    }
    if s.len() % 2 != 0 {
        return Err(format!("odd-length hex ({} digits)", s.len()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| format!("bad hex at {i}: {e}")))
        .collect()
}

/// A word as hex without leading zeros (`0` for zero).
pub fn word_hex(w: &U256) -> String {
    format!("{w:x}")
}

/// Parses a word from hex without a prefix.
pub fn parse_word(s: &str) -> Result<U256, String> {
    if s.is_empty() {
        return Ok(U256::ZERO);
    }
    U256::from_str_radix(s, 16).map_err(|e| format!("bad word {s:?}: {e}"))
}

impl Obs {
    /// A one-line rendering for reports.
    pub fn render(&self) -> String {
        let storage: Vec<String> =
            self.storage.iter().map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v))).collect();
        let logs: Vec<String> = self
            .logs
            .iter()
            .map(|(t, d)| {
                format!("{}/{}", t.iter().map(word_hex).collect::<Vec<_>>().join(","), hex(d))
            })
            .collect();
        format!(
            "{} out=0x{} logs=[{}] storage={{{}}}",
            if self.success { "returned" } else { "failed" },
            hex(&self.output),
            logs.join(";"),
            storage.join(",")
        )
    }
}

impl Outcome {
    /// A one-line rendering for reports.
    pub fn render(&self) -> String {
        match self {
            Outcome::Done(o) => o.render(),
            Outcome::NoResult => "no result (SolidCore's Source.run is none)".into(),
            Outcome::Resource(r) => format!("resource limit ({r})"),
        }
    }
}
