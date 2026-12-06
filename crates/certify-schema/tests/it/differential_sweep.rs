//! Every single-field edit, and every dropped or repeated row, of the reports the differential
//! harness wrote is refused by the reader, or read with the verdict the harness would have drawn
//! from what it then shows and explained by what the report cannot hold.

use super::{envelope, read};
use serde_json::Value;
use solar_certify_schema::{Document, Envelope, VERSION, differential::SourceDifferential};
use std::collections::BTreeMap;

/// The harness's reports, as it wrote them (see `tests/harness/README.md`).
pub(crate) const REPORTS: &[&str] = &[
    "agree",
    "call_diverge",
    "solidcore_diverge",
    "ctor_agree",
    "argctor_agree",
    "ctor_deploy_diverge",
    "ctor_second_diverge",
    "noarg_deploy_diverge",
    "stopped_incomplete",
    "stopped_error",
];

/// Every string of the report's closed sets.
const VARIANTS: &[&str] = &[
    "agree",
    "diverge",
    "incomplete",
    "error",
    "legacy",
    "via-ir",
    "returned",
    "failed",
    "none",
    "reverted",
    "solc-vs-solidcore",
    "solar-vs-solidcore",
    "solc-vs-solar",
    "solidcore-no-result",
    "solidcore-runtime-vs-solidcore",
];

/// What an accepted edit may touch, and why the reader cannot tell it from the harness's own
/// report: the path, the edit (any when empty, else those it starts) and why. A path is its keys
/// joined by `.`, each array index written `[]`; a pattern ending in `.` covers the paths
/// under it.
const EXPLAINED: &[(&str, &str, &str)] = &[
    ("source_sha256", "", "a digest of the source, which the report does not hold"),
    ("solc_sha256", "", "a digest of the solc binary, which the report does not hold"),
    ("solar_runtime_sha256", "", "a digest of solar's runtime, which the report does not hold"),
    ("solar_runtime_overridden", "", "how the runtime was given, which no leg shows"),
    ("solar_deployed_runtime_matches", "", "solar's deployed code, which the report does not hold"),
    ("seed", "", "the generator's seed, which no row shows"),
    ("fuel", "", "SolidCore's fuel, which no row shows"),
    ("solc_pipeline", "", "the solc pipeline, which no row shows"),
    ("contract", "", "a name, which the reader does not hold to a source"),
    ("source", "", "a name, which the reader does not hold to a source"),
    ("solidcore_source", "", "a name, which the reader does not hold to a source"),
    ("error", "", "a stopped check's message, which is free text"),
    ("lean.secs", "", "the Lean leg's measured resources"),
    ("lean.peak_rss_kb", "", "the Lean leg's measured resources"),
    ("lean.memory_cap_mb", "", "the Lean leg's limits, which no row shows"),
    ("lean.timeout_secs", "", "the Lean leg's limits, which no row shows"),
    ("functions", "drop row", "a function, which the reader does not hold to the source"),
    ("functions[]", "", "a function, which the reader does not hold to the source"),
    ("functions[].signature", "", "a function, which the reader does not hold to the source"),
    ("functions[].uncovered", "", "why a function has no calls, which is free text"),
    ("functions[].calls", "+1", "a call stopped on solar's resource limit, which no row shows"),
    ("functions[].compared", "-1", "a call stopped on solar's resource limit, which no row shows"),
    ("functions[].compared", "0", "calls stopped on solar's resource limit, which no row shows"),
    ("divergences", "drop row", "a diverging call: the report does not list agreeing calls"),
    ("divergences[].call.", "", "a call's words and value, which no Lean line repeats"),
    ("divergences[].solc", "", "an EVM leg's result on a call, which no other field repeats"),
    ("divergences[].solar", "", "an EVM leg's result on a call, which no other field repeats"),
    ("divergences[].solidcore", "", "SolidCore's result on a call: the log drops its R lines"),
    (
        "divergences[].solidcore_runtime",
        "",
        "SolidCore's result on a call: the log drops its R lines",
    ),
    ("divergences[].index", "", "a call's index among calls the report does not list"),
    ("deployment.runs[].solar", "", "solar's deployment, which no Lean line shows"),
];

/// A mutant: the path its edit touches, the edit, and the report it leaves.
#[derive(Clone)]
struct Mutant {
    path: String,
    edit: String,
    value: Value,
}

/// The harness's report `name`, as the reader takes it.
pub(crate) fn report(name: &str) -> Value {
    let text = read(&format!("tests/harness/{name}.json"));
    let mut v: Value = serde_json::from_slice(&text).unwrap();
    // The harness omits a stopped check's `functions` when it has none; the interchange writes
    // `null`.
    if let Some(o) = v.as_object_mut()
        && !o.contains_key("deployment")
    {
        o.entry("functions").or_insert(Value::Null);
    }
    v
}

/// Reads `body` as a `source_differential`.
pub(crate) fn decode(body: &Value) -> Result<SourceDifferential, String> {
    let text = envelope(&VERSION.to_string(), "source_differential", &body.to_string());
    match Envelope::from_json(&text) {
        Ok(Envelope { document: Document::SourceDifferential(d), .. }) => Ok(d),
        Ok(_) => Err("not a source_differential".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// `path` with each array index written `[]`.
fn shape(path: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in path.chars() {
        match c {
            '[' => {
                out.push_str("[]");
                inside = true;
            }
            ']' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// The value at `path` (keys joined by `.`, indices in brackets) of `v`.
fn at<'a>(v: &'a mut Value, path: &str) -> &'a mut Value {
    let mut at = v;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (key, rest) = part.split_once('[').map_or((part, ""), |(k, r)| (k, r));
        if !key.is_empty() {
            at = at.get_mut(key).unwrap();
        }
        for index in rest.split('[').filter(|i| !i.is_empty()) {
            at = at.get_mut(index.trim_end_matches(']').parse::<usize>().unwrap()).unwrap();
        }
    }
    at
}

/// `root` with the value at `path` replaced by `to`.
fn with(root: &Value, path: &str, to: Value) -> Value {
    let mut m = root.clone();
    *at(&mut m, path) = to;
    m
}

/// `path`'s child `key`.
fn child(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_string() } else { format!("{path}.{key}") }
}

/// Every edit of one field, row or key of `v`, which sits at `path` in `root`.
fn mutants(root: &Value, v: &Value, path: &str, out: &mut Vec<Mutant>) {
    let mut put = |edit: String, to: Value| {
        out.push(Mutant { path: path.to_string(), edit, value: with(root, path, to) });
    };
    match v {
        Value::Null => {
            put("null to a string".into(), Value::String("0".into()));
            put("null to a number".into(), Value::from(0));
            put("null to an array".into(), Value::Array(vec![]));
        }
        Value::Bool(b) => put("negate".into(), Value::Bool(!b)),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                put("+1".into(), Value::from(u + 1));
                if u > 0 {
                    put("-1".into(), Value::from(u - 1));
                    put("0".into(), Value::from(0));
                }
            } else if let Some(f) = n.as_f64() {
                put("+1".into(), Value::from(f + 1.0));
                put("0".into(), Value::from(0.0));
            }
        }
        Value::String(s) => {
            if let Some(last) = s.chars().last() {
                put("empty".into(), Value::String(String::new()));
                let mut flipped = s[..s.len() - last.len_utf8()].to_string();
                flipped.push(if last == '0' { '1' } else { '0' });
                put("flip the last character".into(), Value::String(flipped));
            }
            put("append 0".into(), Value::String(format!("{s}0")));
            if VARIANTS.contains(&s.as_str()) {
                for &other in VARIANTS.iter().filter(|&&o| o != s) {
                    put(format!("to {other}"), Value::String(other.into()));
                }
            }
            let lines: Vec<&str> = s.lines().collect();
            if lines.len() > 1 {
                for i in 0..lines.len() {
                    let mut dropped = lines.clone();
                    dropped.remove(i);
                    put(format!("drop line {i}"), Value::String(dropped.join("\n")));
                    let mut repeated = lines.clone();
                    repeated.insert(i, lines[i]);
                    put(format!("repeat line {i}"), Value::String(repeated.join("\n")));
                }
            }
        }
        Value::Array(items) => {
            for i in 0..items.len() {
                let mut dropped = items.clone();
                dropped.remove(i);
                put(format!("drop row {i}"), Value::Array(dropped));
                let mut repeated = items.clone();
                repeated.insert(i, items[i].clone());
                put(format!("repeat row {i}"), Value::Array(repeated));
            }
            for (i, item) in items.iter().enumerate() {
                mutants(root, item, &format!("{path}[{i}]"), out);
            }
        }
        Value::Object(o) => {
            for key in o.keys() {
                let mut without = o.clone();
                without.remove(key);
                let value = with(root, path, Value::Object(without));
                out.push(Mutant { path: child(path, key), edit: "remove".into(), value });
            }
            for (key, item) in o {
                mutants(root, item, &child(path, key), out);
            }
        }
    }
}

/// `v`'s summary re-derived from its rows as the harness derives it: the call counts from the
/// functions, the incomplete functions, the deployment's kinds and the verdict. `None` for a
/// check that stopped, or a report too broken to derive from.
fn rederive(v: &Value) -> Option<Value> {
    let mut v = v.clone();
    let o = v.as_object_mut()?;
    o.get("deployment")?;
    let fns = o.get("functions")?.as_array()?.clone();
    let sum = |k: &str| fns.iter().map(|f| f.get(k).and_then(Value::as_u64).unwrap_or(0)).sum();
    let (calls, compared): (u64, u64) = (sum("calls"), sum("compared"));
    let solc_skipped = o.get("skipped_solc_resource_limit").and_then(Value::as_u64).unwrap_or(0);
    o.insert("calls".into(), calls.into());
    o.insert("compared".into(), compared.into());
    let solar_skipped = calls.saturating_sub(compared).saturating_sub(solc_skipped);
    o.insert("skipped_resource_limit".into(), solar_skipped.into());
    let incomplete: Vec<Value> = fns
        .iter()
        .filter(|f| f.get("compared").and_then(Value::as_u64) == Some(0))
        .filter_map(|f| f.get("signature").cloned())
        .collect();
    let complete = incomplete.is_empty();
    o.insert("incomplete_functions".into(), Value::Array(incomplete));
    let diverges = o.get("divergences").and_then(Value::as_array).is_some_and(|d| !d.is_empty());
    let deployment = o.get_mut("deployment")?.as_object_mut()?;
    let kinds: Vec<Value> = deployment
        .get("runs")?
        .as_array()?
        .iter()
        .filter_map(|r| r.get("divergences").and_then(Value::as_array))
        .flatten()
        .cloned()
        .collect();
    let deployment_diverges = !kinds.is_empty();
    deployment.insert("divergences".into(), Value::Array(kinds));
    let verdict = if diverges || deployment_diverges {
        "diverge"
    } else if !complete || compared == 0 {
        "incomplete"
    } else {
        "agree"
    };
    o.insert("verdict".into(), verdict.into());
    Some(v)
}

/// Lean's log up to and including its `END` line.
fn log_head(v: &Value) -> Option<Vec<String>> {
    let log = v.get("lean")?.get("log")?.as_str()?;
    let lines: Vec<String> = log.lines().map(str::to_string).collect();
    let end = lines.iter().position(|l| l == "END")?;
    Some(lines[..=end].to_vec())
}

/// Why an accepted mutant of `original` is one the reader cannot tell from it, if it is.
fn explained(original: &Value, m: &Mutant) -> Option<&'static str> {
    let shape = shape(&m.path);
    if shape == "lean.log" {
        let same = log_head(original) == log_head(&m.value);
        return same.then_some("Lean's log after its END line: warnings and stderr text");
    }
    EXPLAINED.iter().find_map(|&(pattern, edit, why)| {
        let hit = match pattern.strip_suffix('.') {
            Some(prefix) => shape.starts_with(pattern) && shape.len() > prefix.len(),
            None => shape == pattern,
        };
        (hit && m.edit.starts_with(edit)).then_some(why)
    })
}

/// Every edit of every report the harness wrote, as written and with its summary re-derived to
/// match, is refused or explained, and every accepted one carries the verdict its rows show.
#[test]
fn harness_report_mutants_are_refused_or_explained() {
    let mut counts: BTreeMap<(&str, &str), [usize; 3]> = BTreeMap::new();
    let mut classes: BTreeMap<&str, usize> = BTreeMap::new();
    let mut unexplained = vec![];
    for &name in REPORTS {
        let original = report(name);
        decode(&original).unwrap_or_else(|e| panic!("{name}: the harness's report: {e}"));
        let mut all = vec![];
        mutants(&original, &original, "", &mut all);
        for m in &all {
            let modes = [("raw", Some(m.value.clone())), ("rederived", rederive(&m.value))];
            for (mode, value) in modes {
                let Some(value) = value else { continue };
                if value == original || (mode == "rederived" && value == m.value) {
                    continue;
                }
                let count = counts.entry((name, mode)).or_default();
                let Ok(read) = decode(&value) else {
                    count[0] += 1;
                    continue;
                };
                count[1] += 1;
                // An accepted report carries the verdict the harness would draw from its rows.
                if let SourceDifferential::Ran(r) = &read {
                    let derived = rederive(&value).unwrap();
                    let verdict = serde_json::to_value(r.verdict).unwrap();
                    assert_eq!(verdict, derived["verdict"], "{name} {mode}: {} {}", m.path, m.edit);
                }
                let Some(why) = explained(&original, &Mutant { value, ..m.clone() }) else {
                    unexplained.push(format!("{name} {mode}: {} {}", m.path, m.edit));
                    continue;
                };
                count[2] += 1;
                *classes.entry(why).or_default() += 1;
            }
        }
    }
    let total = counts.values().fold([0; 3], |t, c| [t[0] + c[0], t[1] + c[1], t[2] + c[2]]);
    for ((name, mode), [refused, accepted, explained]) in &counts {
        println!("{name} {mode}: {refused} refused, {accepted} accepted, {explained} explained");
    }
    println!("all: {} refused, {} accepted, {} explained", total[0], total[1], total[2]);
    for (why, n) in &classes {
        println!("{n:6} {why}");
    }
    assert!(unexplained.is_empty(), "accepted and unexplained:\n{}", unexplained.join("\n"));
}
