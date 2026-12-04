//! The SolidCore leg: the contract through solidity-lean's own front end
//! (scripts/solc_ast_to_lean_source.py with the pinned solc), then every call through
//! `SolidCore.Refinement.Source.result?` and `Source.observe`, the published statement's source
//! side, evaluated by Lean. This is testing, not proof: `#eval` runs the compiled interpreter.

use crate::obs::{Call, Obs, Outcome, hex, parse_word, unhex, word_hex};
use alloy_primitives::U256;
use std::{
    collections::BTreeMap,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// The front end's Lean AST of `contract` in `sol`, in namespace `DiffHarness.Src`.
pub fn import(lean_dir: &Path, solc: &Path, sol: &Path, contract: &str) -> Result<String, String> {
    // -B: nothing is written under the checkout (no bytecode cache next to the front end).
    let out = Command::new("python3")
        .args(["-I", "-B"])
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .arg(lean_dir.join("scripts/solc_ast_to_lean_source.py"))
        .arg(sol)
        .args(["--contract", contract, "--namespace", "DiffHarness.Src", "--body-only", "--solc"])
        .arg(solc)
        .env("CONTEST_DISABLE_CACHE", "1")
        .current_dir(sol.parent().unwrap_or(Path::new(".")))
        .output()
        .map_err(|e| format!("running the front end: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "the front end refuses: {}",
            String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("")
        ));
    }
    importer_body(&String::from_utf8_lossy(&out.stdout), contract)
}

/// The importer's Lean output, checked as the whole module the importer renders
/// (scripts/solc_ast_to_lean_source.py's render_module with `--body-only` and namespace
/// `DiffHarness.Src`):
///
/// ```text
/// namespace DiffHarness
/// namespace Src
/// def importedSourceName : String := "..."
/// def importedContractDecl0 : ContractDecl := ...   (one or more, numbered from 0)
/// def importedContract : ContractDecl := importedContractDeclK
/// def importedContracts : List ContractDecl := [importedContractDecl0, ...]
/// def importedSourceUnit : SourceUnit := { items := [...] }
/// def importedContractAccepted : Bool := ...
/// end Src
/// end DiffHarness
/// ```
///
/// Every definition must be there, in that order and once, with a nonempty value whose
/// brackets balance outside string and character literals; the declarations' list and the
/// selected contract must name declarations the module defines, the selected one being
/// `contract`; the source unit must hold `SourceItem.contract` of exactly those declarations, each
/// once and in order; and nothing may follow the
/// closing `end`s. Truncated, partial or empty output is refused, so two importer runs
/// that print the same incomplete text never compare equal.
pub(crate) fn importer_body(stdout: &str, contract: &str) -> Result<String, String> {
    let refuse = |why: String| Err(format!("the front end printed no complete Lean module: {why}"));
    let lines: Vec<&str> = stdout.lines().collect();
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    let (Some(first), Some(last)) = (first, last) else { return refuse("it is empty".into()) };
    let body = &lines[first..=last];
    if body.len() < 4
        || body[0] != "namespace DiffHarness"
        || body[1] != "namespace Src"
        || body[body.len() - 2] != "end Src"
        || body[body.len() - 1] != "end DiffHarness"
    {
        return refuse("it does not open and close namespace DiffHarness.Src".into());
    }
    // The definitions: each starts at a line `def NAME : TYPE :=` and runs to the next one.
    let mut defs: Vec<(&str, &str, String)> = vec![];
    for line in &body[2..body.len() - 2] {
        if let Some(rest) = line.strip_prefix("def ") {
            let Some((head, value)) = rest.split_once(" :=") else {
                return refuse(format!("a definition without `:=`: {line}"));
            };
            let Some((name, ty)) = head.split_once(" : ") else {
                return refuse(format!("a definition without a type: {line}"));
            };
            defs.push((name, ty, value.to_string()));
        } else if let Some(d) = defs.last_mut() {
            d.2.push('\n');
            d.2.push_str(line);
        } else if !line.trim().is_empty() {
            return refuse(format!("text before the first definition: {line}"));
        }
    }
    let decls = defs.iter().filter(|d| d.0.starts_with("importedContractDecl")).count();
    if decls == 0 {
        return refuse("no contract declaration".into());
    }
    let mut want: Vec<(String, &str)> = vec![("importedSourceName".into(), "String")];
    want.extend((0..decls).map(|i| (format!("importedContractDecl{i}"), "ContractDecl")));
    want.extend([
        ("importedContract".into(), "ContractDecl"),
        ("importedContracts".into(), "List ContractDecl"),
        ("importedSourceUnit".into(), "SourceUnit"),
        ("importedContractAccepted".into(), "Bool"),
    ]);
    let got: Vec<(String, &str)> = defs.iter().map(|d| (d.0.to_string(), d.1)).collect();
    if got != want {
        return refuse(format!(
            "its definitions are {:?}, expected {:?}",
            got.iter().map(|g| &g.0).collect::<Vec<_>>(),
            want.iter().map(|w| &w.0).collect::<Vec<_>>()
        ));
    }
    // The source name is the one definition the frontend comparison leaves out (each compiler
    // names the source its own way), so it must be nothing but a string literal on its line.
    if let Some((_, _, v)) = defs.iter().find(|d| d.0 == "importedSourceName")
        && !is_string_literal(v.trim())
    {
        return refuse("importedSourceName is not one string literal".into());
    }
    for (name, _, value) in &defs {
        if value.trim().is_empty() {
            return refuse(format!("{name} has no value"));
        }
        if let Err(e) = balanced(value) {
            return refuse(format!("{name}: {e}"));
        }
    }
    let value = |n: &str| defs.iter().find(|d| d.0 == n).map(|d| d.2.trim()).unwrap_or("");
    let names: Vec<String> = (0..decls).map(|i| format!("importedContractDecl{i}")).collect();
    if !names.iter().any(|n| value("importedContract") == n) {
        return refuse("importedContract names no declaration of the module".into());
    }
    if value("importedContracts") != format!("[{}]", names.join(", ")) {
        return refuse("importedContracts does not list every declaration".into());
    }
    for n in &names {
        if !value(n).starts_with("{ kind := ContractKind.") || !value(n).ends_with('}') {
            return refuse(format!("{n} is not a contract declaration"));
        }
    }
    let unit = value("importedSourceUnit");
    if !unit.starts_with("{ items := [") || !unit.ends_with("] }") {
        return refuse("importedSourceUnit is not a source unit".into());
    }
    // The source unit's items, split at top-level commas: each is one of the importer's
    // `SourceItem`s, and the contracts it holds are the items `SourceItem.contract NAME`.
    let inner = &unit["{ items := [".len()..unit.len() - "] }".len()];
    let mut held = vec![];
    for item in top_level_items(inner)? {
        let words: Vec<&str> = item.split_whitespace().collect();
        let Some(kind) = words.first().and_then(|w| w.strip_prefix("SourceItem.")) else {
            return refuse(format!(
                "importedSourceUnit has an item that is not a SourceItem: {item}"
            ));
        };
        if !SOURCE_ITEMS.contains(&kind) {
            return refuse(format!("importedSourceUnit has an unknown item SourceItem.{kind}"));
        }
        if kind == "contract" {
            let [_, name] = words[..] else {
                return refuse(format!(
                    "importedSourceUnit has a contract item that is not a name: {item}"
                ));
            };
            held.push(name);
        }
    }
    if held != names.iter().map(String::as_str).collect::<Vec<_>>() {
        return refuse(format!("importedSourceUnit holds the contracts {held:?}, not {names:?}"));
    }
    let selected = value(value("importedContract"));
    let named = format!("name := {}", lean_string(contract));
    if selected.lines().nth(1).map(str::trim) != Some(named.as_str()) {
        return refuse(format!("importedContract is not the declaration of {contract}"));
    }
    Ok(stdout.to_string())
}

/// The `SourceItem` constructors the importer renders (scripts/solc_ast_to_lean_source.py's
/// source_item_from_node and pragma_from_node).
const SOURCE_ITEMS: &[&str] = &[
    "pragma",
    "contract",
    "freeFunction",
    "freeConstant",
    "freeEvent",
    "freeError",
    "freeStruct",
    "freeEnum",
    "freeUserValueType",
    "usingDecl",
];

/// The items of a list's text, split at its top-level commas (outside brackets and literals).
fn top_level_items(text: &str) -> Result<Vec<&str>, String> {
    let mut out = vec![];
    let mut start = 0;
    for at in scan(text)? {
        out.push(text[start..at].trim());
        start = at + 1;
    }
    let last = text[start..].trim();
    if !(out.is_empty() && last.is_empty()) {
        out.push(last);
    }
    if out.iter().any(|i| i.is_empty()) {
        return Err(format!(
            "the front end printed no complete Lean module: an empty list item in {text}"
        ));
    }
    Ok(out)
}

/// Whether `s` is exactly one Lean string literal: a quote, characters with backslash
/// escapes and no raw newline, and the closing quote as its last character.
pub(crate) fn is_string_literal(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 2 || b[0] != b'"' {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'\n' | b'\r' => return false,
            b'"' => return i == b.len() - 1,
            _ => i += 1,
        }
    }
    false
}

/// A Lean string literal of `s`, escaped as the importer escapes names.
fn lean_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Checks that `()`, `[]` and `{}` balance and nest in Lean text, outside string
/// (`"..."`, with backslash escapes) and character (`'x'`, `'\n'`) literals.
pub(crate) fn balanced(text: &str) -> Result<(), String> {
    scan(text).map(|_| ())
}

/// Scans Lean text as [balanced] does, returning the byte offsets of its top-level commas.
fn scan(text: &str) -> Result<Vec<usize>, String> {
    let c: Vec<(usize, char)> = text.char_indices().collect();
    let ch = |i: usize| c.get(i).map(|x| x.1);
    let mut stack = vec![];
    let mut commas = vec![];
    let mut i = 0;
    while i < c.len() {
        match c[i].1 {
            '"' => {
                i += 1;
                while i < c.len() && c[i].1 != '"' {
                    i += if c[i].1 == '\\' { 2 } else { 1 };
                }
                if i >= c.len() {
                    return Err("an unterminated string".into());
                }
            }
            '\'' if ch(i + 1).is_some_and(|x| x != '\\') && ch(i + 2) == Some('\'') => i += 2,
            '\'' if ch(i + 1) == Some('\\') && ch(i + 3) == Some('\'') => i += 3,
            o @ ('(' | '[' | '{') => stack.push(o),
            x @ (')' | ']' | '}') => {
                let want = match x {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.pop() != Some(want) {
                    return Err(format!("an unmatched `{x}`"));
                }
            }
            ',' if stack.is_empty() => commas.push(c[i].0),
            _ => {}
        }
        i += 1;
    }
    match stack.last() {
        None => Ok(commas),
        Some(o) => Err(format!("an unclosed `{o}`")),
    }
}

/// How a list of constructor words is written in the Lean file and its output.
pub(crate) fn ctor_key(w: &[U256]) -> String {
    w.iter().map(word_hex).collect::<Vec<_>>().join(",")
}

fn call_line(c: &Call, ws: &Option<Vec<U256>>) -> String {
    let st: Vec<String> =
        c.storage.iter().map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v))).collect();
    let ws = match ws {
        None => "-".to_string(),
        Some(w) => w.iter().map(word_hex).collect::<Vec<_>>().join(","),
    };
    format!("\"{}|{}|{}|{}|{:x}\"", hex(&c.data), word_hex(&c.value), st.join(","), ws, c.caller)
}

/// The Lean file that evaluates every call. A call with constructor words `ws` runs on the
/// contract deployed with them (`Source.resultFromArgs?`); one without uses `Source.resultFrom?`.
/// Every call also runs on the runtime code alone (`Generic.Loop.runtimeResultFrom?`).
pub fn file(
    body: &str,
    contract: &str,
    fuel: u64,
    calls: &[(Call, Option<Vec<U256>>)],
    ctors: &[Vec<U256>],
) -> String {
    let lines: Vec<String> = calls.iter().map(|(c, w)| call_line(c, w)).collect();
    let ctor_lines: Vec<String> = ctors.iter().map(|w| format!("\"{}\"", ctor_key(w))).collect();
    format!(
        r#"import SolidCore.Refinement.Statement
import SolidCore.Refinement.Generic.StageFrom

open SolidCore.Solidity

{body}

namespace DiffHarness

open SolidCore.Refinement

def hexDigit (n : Nat) : Char := "0123456789abcdef".toList.getD (n % 16) '0'
def hexBytes (bs : List Nat) : String :=
  String.ofList (bs.foldr (fun b acc => hexDigit (b / 16) :: hexDigit b :: acc) [])
def hexNat (n : Nat) : String := String.ofList (Nat.toDigits 16 n)
def hexVal (c : Char) : Nat :=
  if c.isDigit then c.toNat - 48 else if 'a' ≤ c ∧ c ≤ 'f' then c.toNat - 87 else 0
def parseNat (s : String) : Nat := s.foldl (fun acc c => acc * 16 + hexVal c) 0
def parseBytes : List Char → List Nat
  | a :: b :: r => (hexVal a * 16 + hexVal b) :: parseBytes r
  | _ => []
def parsePair (s : String) : Nat × Nat :=
  match s.splitOn ":" with
  | [k, v] => (parseNat k, parseNat v)
  | _ => (0, 0)
def parseWords (s : String) : List Nat := ((s.splitOn ",").filter (· ≠ "")).map parseNat
def parseCall (s : String) : SolarTV.Call :=
  match s.splitOn "|" with
  | [cd, v, st, _, _] =>
    {{ calldata := ⟨((parseBytes cd.toList).map UInt8.ofNat).toArray⟩, callvalue := parseNat v,
      storage := ((st.splitOn ",").filter (· ≠ "")).map parsePair }}
  | _ => {{ calldata := ByteArray.empty, callvalue := 0, storage := [] }}

def storageLine (m : SolidCore.Solidity.Source.StorageMap) : String :=
  let l := ((m.toList.map fun kv => (kv.1 % 2 ^ 256, kv.2 % 2 ^ 256)).filter
    (fun kv => kv.2 != 0)).toArray.qsort (fun a b => a.1 < b.1)
  String.intercalate "," (l.toList.map fun kv => hexNat kv.1 ++ ":" ++ hexNat kv.2)

def showResult (call : SolarTV.Call) (r : Option SolidCore.Solidity.TypeCheck.CoreAbiCallResult) :
    String :=
  match r with
  | none => "none"
  | some res =>
    let obs := SolidCore.Refinement.Source.observe call res
    let logs := String.intercalate ";" (obs.logs.map fun l =>
      String.intercalate "," (l.1.map hexNat) ++ "/" ++ hexBytes l.2)
    "ok " ++ (if obs.success then "1" else "0") ++ " out=" ++ hexBytes obs.output ++
      " logs=" ++ logs ++ " st=" ++ (if obs.success then storageLine res.state.storage else "keep")

def deployLine (fuel : Nat) (c : SolidCore.Solidity.TypeCheck.CheckedContract) : String :=
  let base := c.core.context
  let context := {{ base with sender := callerAddress, self := selfAddress, value := 0 }}
  match SolidCore.Solidity.TypeCheck.CheckedContract.constructWithContext? fuel c context
      SolidCore.Solidity.Source.State.empty SolidCore.Refinement.selfAddress 0 [] with
  | some (SolidCore.Solidity.Source.CallResult.returned deployed _) =>
    "returned st=" ++ storageLine deployed.storage
  | some _ => "failed"
  | none => "none"

def deployArgsLine (fuel : Nat) (c : SolidCore.Solidity.TypeCheck.CheckedContract) (ws : List Nat) :
    String :=
  match SolidCore.Refinement.Source.deployArgs? fuel ws c with
  | some (SolidCore.Solidity.Source.CallResult.returned deployed _) =>
    "returned st=" ++ storageLine deployed.storage
  | some _ => "failed"
  | none => "none"

def mainResult (fuel : Nat) (c : SolidCore.Solidity.TypeCheck.CheckedContract) (s : String)
    (call : SolarTV.Call) : Option SolidCore.Solidity.TypeCheck.CoreAbiCallResult :=
  match s.splitOn "|" with
  | [_, _, _, "-", sender] => SolidCore.Refinement.Source.resultFrom? (parseNat sender) fuel c call
  | [_, _, _, ws, sender] =>
    SolidCore.Refinement.Source.resultFromArgs? (parseNat sender) fuel (parseWords ws) c call
  | _ => none

def fuel : Nat := {fuel}

def ctors : List String := [{ctors}]

def calls : List String := [
  {calls}]

def main : IO Unit := do
  match SolidCore.Solidity.TypeCheck.CheckedInput.contract DiffHarness.Src.importedSourceUnit
      "{contract}" with
  | .error _ => IO.println "CONTRACT refused"
  | .ok c =>
    IO.println ("DEPLOY " ++ deployLine fuel c)
    for w in ctors do
      IO.println ("DEPLOYW " ++ w ++ " " ++ deployArgsLine fuel c (parseWords w))
    let mut i := 0
    for s in calls do
      let call := parseCall s
      IO.println ("R " ++ toString i ++ " " ++ showResult call (mainResult fuel c s call) ++ " ## " ++
        showResult call (SolidCore.Refinement.Generic.Loop.runtimeResultFrom?
          (parseNat ((s.splitOn "|").getD 4 "")) fuel c call))
      i := i + 1
    IO.println "END"

#eval main

end DiffHarness
"#,
        calls = lines.join(",\n  "),
        ctors = ctor_lines.join(", "),
    )
}

/// What SolidCore's construction did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deploy {
    Returned(BTreeMap<U256, U256>),
    Failed,
    NoResult,
}

/// A Lean run of every call, with its resources.
pub struct Run {
    pub deploy: Deploy,
    /// SolidCore's construction with each list of constructor words, by the words' hex.
    pub deploy_args: BTreeMap<String, Deploy>,
    /// The statement's source side on each call.
    pub results: Vec<Outcome>,
    /// The runtime code alone on each call.
    pub runtime: Vec<Outcome>,
    pub secs: f64,
    pub peak_rss_kb: Option<u64>,
    pub log_tail: String,
}

/// A word Lean printed: nonempty lowercase hex, as `hexNat` prints it.
/// Exactly as `hexNat` prints a word: lowercase, no leading zero (`0` for zero), at most 64
/// digits.
fn lean_word(s: &str) -> Result<U256, String> {
    let canonical = !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && (s == "0" || !s.starts_with('0'));
    if !canonical {
        return Err(format!("bad word {s:?}"));
    }
    parse_word(s)
}

/// Bytes exactly as `hexBytes` prints them: two lowercase digits each, nothing else.
fn lean_bytes(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 || !s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(format!("bad bytes {s:?}"));
    }
    unhex(s)
}

/// A storage map as Lean prints it: `slot:value` pairs joined by `,`, each slot once and
/// each value nonzero (zero slots are left out). Anything else is malformed, not an observation.
fn storage(s: &str) -> Result<BTreeMap<U256, U256>, String> {
    let mut m = BTreeMap::new();
    if s.is_empty() {
        return Ok(m);
    }
    for kv in s.split(',') {
        let (k, v) = kv.split_once(':').ok_or_else(|| format!("bad storage entry {kv:?}"))?;
        let (k, v) = (lean_word(k)?, lean_word(v)?);
        if v.is_zero() {
            return Err(format!("storage entry {kv:?} has a zero value"));
        }
        if m.insert(k, v).is_some() {
            return Err(format!("storage slot {k:x} printed twice"));
        }
    }
    Ok(m)
}

fn result(rest: &str, call: &Call) -> Result<Outcome, String> {
    if rest == "none" {
        return Ok(Outcome::NoResult);
    }
    let rest = rest.strip_prefix("ok ").ok_or_else(|| format!("bad result {rest}"))?;
    let (succ, rest) = rest.split_once(" out=").ok_or("no out=")?;
    let (out, rest) = rest.split_once(" logs=").ok_or("no logs=")?;
    let (logs, st) = rest.rsplit_once(" st=").ok_or("no st=")?;
    let success = match succ {
        "1" => true,
        "0" => false,
        _ => return Err(format!("bad success marker {succ:?}")),
    };
    let mut ls = vec![];
    if !logs.is_empty() {
        for l in logs.split(';') {
            let (t, d) = l.split_once('/').ok_or_else(|| format!("bad log {l:?}"))?;
            let topics = if t.is_empty() {
                vec![]
            } else {
                t.split(',').map(lean_word).collect::<Result<Vec<_>, _>>()?
            };
            ls.push((topics, lean_bytes(d)?));
        }
    }
    // A failed call keeps its initial storage and emits no logs (Source.observe).
    if !success && !ls.is_empty() {
        return Err("a failed call printed logs".into());
    }
    let storage = match (success, st) {
        (false, "keep") => call.storage_map(),
        (true, st) if st != "keep" => storage(st)?,
        _ => {
            return Err(format!(
                "storage {st:?} does not fit a call that {}",
                if success { "returned" } else { "failed" }
            ));
        }
    };
    Ok(Outcome::Done(Obs { success, output: lean_bytes(out)?, logs: ls, storage }))
}

/// Runs the file with `lake env lean -M mem_mb` in `lean_dir`.
pub fn run(
    lean_dir: &Path,
    lake: &Path,
    work: &Path,
    src: &str,
    calls: &[Call],
    ctors: &[Vec<U256>],
    mem_mb: u64,
    timeout: Duration,
) -> Result<Run, String> {
    let LeanExit { ok, out, err, secs } =
        run_lean(lean_dir, lake, work, "Diff", src, mem_mb, timeout)?;
    let peak_rss_kb = err
        .lines()
        .find_map(|l| l.trim().strip_prefix("Maximum resident set size (kbytes): "))
        .and_then(|v| v.trim().parse().ok());
    let tail: String = format!("{out}\n{err}")
        .lines()
        .filter(|l| {
            !l.trim_start().starts_with("R ")
                && !l.contains("Maximum resident")
                && !l.trim().is_empty()
        })
        .take(12)
        .collect::<Vec<_>>()
        .join("\n");
    let keys: Vec<String> = ctors.iter().map(|w| ctor_key(w)).collect();
    let parsed = parse_output(&out, ok, &tail, calls, &keys)?;
    Ok(Run {
        deploy: parsed.deploy,
        deploy_args: parsed.deploy_args,
        results: parsed.results,
        runtime: parsed.runtime,
        secs,
        peak_rss_kb,
        log_tail: tail,
    })
}

/// A finished Lean run: whether it exited successfully, its standard output and error, and its
/// wall time.
struct LeanExit {
    ok: bool,
    out: String,
    err: String,
    secs: f64,
}

/// Writes `src` to `work/NAME.lean` and runs `lake env lean -M mem_mb` on it in `lean_dir`, in its
/// own process group, killed whole at `timeout`.
fn run_lean(
    lean_dir: &Path,
    lake: &Path,
    work: &Path,
    name: &str,
    src: &str,
    mem_mb: u64,
    timeout: Duration,
) -> Result<LeanExit, String> {
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let path = work.join(format!("{name}.lean"));
    std::fs::write(&path, src).map_err(|e| e.to_string())?;
    let (out_file, err_file) = (work.join(format!("{name}.out")), work.join(format!("{name}.err")));
    let time = Path::new("/usr/bin/time");
    // The RSS field comes from GNU time. BSD time on macOS does not accept -v.
    let mut cmd = if cfg!(target_os = "linux") && time.exists() {
        let mut c = Command::new(time);
        c.arg("-v").arg(lake);
        c
    } else {
        Command::new(lake)
    };
    cmd.args(["env", "lean", &format!("-M{mem_mb}")])
        .arg(&path)
        .current_dir(lean_dir)
        .env("LEAN_NUM_THREADS", "1")
        .stdout(Stdio::from(std::fs::File::create(&out_file).map_err(|e| e.to_string())?))
        .stderr(Stdio::from(std::fs::File::create(&err_file).map_err(|e| e.to_string())?));
    // Its own process group, so a timeout stops lake and every Lean process it started.
    cmd.process_group(0);
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|e| format!("running lake: {e}"))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if start.elapsed() > timeout {
            let _ =
                Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).status();
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Lean did not finish in {}s", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let secs = start.elapsed().as_secs_f64();
    let out = std::fs::read_to_string(&out_file).unwrap_or_default();
    let err = std::fs::read_to_string(&err_file).unwrap_or_default();
    Ok(LeanExit { ok: status.success(), out, err, secs })
}

/// Has Lean elaborate the importer's module (`importer_body`'s text) against SolidCore: every
/// item's payload must elaborate, so text that merely looks like a module is refused. Returns
/// whether SolidCore's type checker accepts the module's source unit, computed by this file's
/// own `#eval` of `TypeCheck.TypecheckedInput.checkedSourceUnit`, not read from the module's
/// `importedContractAccepted`. The run must exit successfully and print exactly one
/// `MODULE true` or `MODULE false` line.
/// The Lean file [elaborate_module] runs.
pub(crate) fn module_file(module: &str) -> String {
    format!(
        "import SolidCore.Solidity.Checked\n\nopen SolidCore.Solidity\n\n{module}\n\n#eval IO.println (\"MODULE \" ++ toString (SolidCore.Solidity.TypeCheck.Result.isOk (SolidCore.Solidity.TypeCheck.TypecheckedInput.checkedSourceUnit DiffHarness.Src.importedSourceUnit)))\n"
    )
}

pub fn elaborate_module(
    lean_dir: &Path,
    lake: &Path,
    work: &Path,
    module: &str,
    mem_mb: u64,
    timeout: Duration,
) -> Result<bool, String> {
    let run = run_lean(lean_dir, lake, work, "Module", &module_file(module), mem_mb, timeout)?;
    module_output(&run.out, run.ok, &run.err)
}

/// Reads the module run's output: a successful exit and exactly the one line `MODULE true` or
/// `MODULE false`, nothing else.
pub(crate) fn module_output(out: &str, exited_ok: bool, err: &str) -> Result<bool, String> {
    let lines: Vec<&str> = out.lines().collect();
    let accepted = match lines[..] {
        ["MODULE true"] => true,
        ["MODULE false"] => false,
        _ => {
            let first = out.lines().chain(err.lines()).find(|l| !l.trim().is_empty());
            return Err(format!(
                "Lean does not elaborate the importer's module: {}",
                first.unwrap_or("no output")
            ));
        }
    };
    if !exited_ok {
        return Err(format!("Lean exited with an error elaborating the module: {err}"));
    }
    Ok(accepted)
}

/// What the Lean run printed, parsed.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub deploy: Deploy,
    pub deploy_args: BTreeMap<String, Deploy>,
    pub results: Vec<Outcome>,
    pub runtime: Vec<Outcome>,
}

/// Parses the Lean run's output. The run must have exited successfully as well as printed every
/// result and its END line: output followed by an error (a later command failing, a crash after
/// printing) is refused.
pub(crate) fn parse_output(
    out: &str,
    exited_ok: bool,
    tail: &str,
    calls: &[Call],
    ctors: &[String],
) -> Result<Parsed, String> {
    let mut deploy = None;
    let mut deploy_args = BTreeMap::new();
    let mut results: Vec<Option<Outcome>> = vec![None; calls.len()];
    let mut runtime: Vec<Option<Outcome>> = vec![None; calls.len()];
    let parse_deploy = |d: &str| -> Result<Deploy, String> {
        Ok(match d {
            "failed" => Deploy::Failed,
            "none" => Deploy::NoResult,
            _ => Deploy::Returned(storage(d.strip_prefix("returned st=").ok_or("bad DEPLOY")?)?),
        })
    };
    // The records, in the one order the file prints them: DEPLOY, each requested DEPLOYW in
    // the order asked, R 0 .. R n-1, then END and nothing after it. Any other line, a blank
    // one included, is refused (the run's diagnostics go to standard error).
    let mut ended = false;
    let mut next_ctor = 0;
    let mut next_call = 0;
    for line in out.lines() {
        if ended {
            return Err(format!("Lean printed after END: {line:?}"));
        }
        if line == "CONTRACT refused" {
            return Err("SolidCore's type checker refuses the imported contract".into());
        }
        if let Some(d) = line.strip_prefix("DEPLOYW ") {
            let (w, d) = d.split_once(' ').ok_or("bad DEPLOYW")?;
            if deploy.is_none()
                || next_call > 0
                || ctors.get(next_ctor).map(String::as_str) != Some(w)
            {
                return Err(format!("Lean printed DEPLOYW {w} out of order or not asked for"));
            }
            next_ctor += 1;
            deploy_args.insert(w.to_string(), parse_deploy(d)?);
        } else if let Some(d) = line.strip_prefix("DEPLOY ") {
            if deploy.is_some() {
                return Err("Lean printed the deployment twice".into());
            }
            deploy = Some(parse_deploy(d)?);
        } else if let Some(r) = line.strip_prefix("R ") {
            let (i, rest) = r.split_once(' ').ok_or("bad R line")?;
            if deploy.is_none() || next_ctor != ctors.len() || i != next_call.to_string() {
                return Err(format!("Lean printed result {i:?} out of order"));
            }
            if next_call >= calls.len() {
                return Err(format!("Lean printed result {i} for a call that does not exist"));
            }
            let (main, rt) = rest.split_once(" ## ").ok_or("bad R line: no runtime result")?;
            results[next_call] = Some(result(main, &calls[next_call])?);
            runtime[next_call] = Some(result(rt, &calls[next_call])?);
            next_call += 1;
        } else if line == "END" {
            ended = true;
        } else {
            return Err(format!("Lean printed a line that is no record: {line:?}"));
        }
    }
    if !ended {
        return Err(format!("Lean stopped before the last call: {tail}"));
    }
    if !exited_ok {
        return Err(format!("Lean exited with an error: {tail}"));
    }
    if let Some(w) = ctors.iter().find(|w| !deploy_args.contains_key(*w)) {
        return Err(format!("Lean printed no deployment with words {w}"));
    }
    let all = |v: Vec<Option<Outcome>>| {
        v.into_iter()
            .enumerate()
            .map(|(i, r)| r.ok_or_else(|| format!("Lean printed no result for call {i}")))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(Parsed {
        deploy: deploy.ok_or("Lean printed no deployment")?,
        deploy_args,
        results: all(results)?,
        runtime: all(runtime)?,
    })
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    #[test]
    fn launches_lean_on_the_host() {
        let work = tempfile::tempdir().unwrap();
        let run = run_lean(
            work.path(),
            Path::new("/usr/bin/true"),
            work.path(),
            "Host",
            "",
            256,
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(run.ok, "{}", run.err);
    }
}
