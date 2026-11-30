//! The SolidCore leg: the contract through solidity-lean's own front end
//! (scripts/solc_ast_to_lean_source.py with the pinned solc), then every call through
//! `SolidCore.Refinement.Source.result?` and `Source.observe`, the published statement's source
//! side, evaluated by Lean. This is testing, not proof: `#eval` runs the compiled interpreter.

use crate::obs::{Call, Obs, Outcome, hex, parse_word, unhex, word_hex};
use revm::primitives::U256;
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
    importer_body(&String::from_utf8_lossy(&out.stdout))
}

/// The importer's Lean output, required to be a body: it declares the imported contract and the
/// source unit (scripts/solc_ast_to_lean_source.py's render_module). Empty or partial output is
/// refused, so two importer runs that print nothing never compare equal.
pub(crate) fn importer_body(stdout: &str) -> Result<String, String> {
    for decl in ["def importedContract : ContractDecl :=", "def importedSourceUnit : SourceUnit :="]
    {
        if !stdout.lines().any(|l| l.trim_end() == decl) {
            return Err(format!("the front end printed no Lean body (no `{decl}`)"));
        }
    }
    Ok(stdout.to_string())
}

fn call_line(c: &Call, ws: &Option<Vec<U256>>) -> String {
    let st: Vec<String> =
        c.storage.iter().map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v))).collect();
    let ws = match ws {
        None => "-".to_string(),
        Some(w) => w.iter().map(word_hex).collect::<Vec<_>>().join(","),
    };
    format!("\"{}|{}|{}|{}\"", hex(&c.data), word_hex(&c.value), st.join(","), ws)
}

/// The Lean file that evaluates every call. A call with constructor words `ws` runs on the
/// contract deployed with them (`Source.resultFromArgs?`, the source side of a statement with
/// constructor arguments); one without runs as `Source.result?`. Every call also runs on the
/// runtime code alone (`Generic.Loop.runtimeResult?`, the loop route's source side).
pub fn file(
    body: &str,
    contract: &str,
    fuel: u64,
    calls: &[(Call, Option<Vec<U256>>)],
    ctors: &[Vec<U256>],
) -> String {
    let lines: Vec<String> = calls.iter().map(|(c, w)| call_line(c, w)).collect();
    let ctor_lines: Vec<String> = ctors
        .iter()
        .map(|w| format!("\"{}\"", w.iter().map(word_hex).collect::<Vec<_>>().join(",")))
        .collect();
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
  | [cd, v, st, _] =>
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
  | [_, _, _, "-"] => SolidCore.Refinement.Source.result? fuel c call
  | [_, _, _, ws] =>
    SolidCore.Refinement.Source.resultFromArgs? callerAddress fuel (parseWords ws) c call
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
        showResult call (SolidCore.Refinement.Generic.Loop.runtimeResult? fuel c call))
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

fn storage(s: &str) -> Result<BTreeMap<U256, U256>, String> {
    let mut m = BTreeMap::new();
    for kv in s.split(',').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once(':').ok_or_else(|| format!("bad storage entry {kv}"))?;
        m.insert(parse_word(k)?, parse_word(v)?);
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
    let success = succ == "1";
    let mut ls = vec![];
    for l in logs.split(';').filter(|x| !x.is_empty()) {
        let (t, d) = l.split_once('/').ok_or("bad log")?;
        let topics = t
            .split(',')
            .filter(|x| !x.is_empty())
            .map(parse_word)
            .collect::<Result<Vec<_>, _>>()?;
        ls.push((topics, unhex(d)?));
    }
    let storage = if st == "keep" { call.storage_map() } else { storage(st)? };
    Ok(Outcome::Done(Obs { success, output: unhex(out)?, logs: ls, storage }))
}

/// Runs the file with `lake env lean -M mem_mb` in `lean_dir`.
pub fn run(
    lean_dir: &Path,
    lake: &Path,
    work: &Path,
    src: &str,
    calls: &[Call],
    mem_mb: u64,
    timeout: Duration,
) -> Result<Run, String> {
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let path = work.join("Diff.lean");
    std::fs::write(&path, src).map_err(|e| e.to_string())?;
    let time = Path::new("/usr/bin/time");
    let mut cmd = if time.exists() {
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
        .stdout(Stdio::from(
            std::fs::File::create(work.join("lean.out")).map_err(|e| e.to_string())?,
        ))
        .stderr(Stdio::from(
            std::fs::File::create(work.join("lean.err")).map_err(|e| e.to_string())?,
        ));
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
    let out = std::fs::read_to_string(work.join("lean.out")).unwrap_or_default();
    let err = std::fs::read_to_string(work.join("lean.err")).unwrap_or_default();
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
    let parsed = parse_output(&out, status.success(), &tail, calls)?;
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
    let mut ended = false;
    for line in out.lines() {
        if line == "CONTRACT refused" {
            return Err("SolidCore's type checker refuses the imported contract".into());
        }
        if let Some(d) = line.strip_prefix("DEPLOYW ") {
            let (w, d) = d.split_once(' ').ok_or("bad DEPLOYW")?;
            deploy_args.insert(w.to_string(), parse_deploy(d)?);
        } else if let Some(d) = line.strip_prefix("DEPLOY ") {
            deploy = Some(parse_deploy(d)?);
        } else if let Some(r) = line.strip_prefix("R ") {
            let (i, rest) = r.split_once(' ').ok_or("bad R line")?;
            let i: usize = i.parse().map_err(|_| "bad index")?;
            let (main, rt) = rest.split_once(" ## ").ok_or("bad R line: no runtime result")?;
            if i >= calls.len() || results[i].is_some() {
                return Err(format!("Lean printed result {i} out of range or twice"));
            }
            results[i] = Some(result(main, &calls[i])?);
            runtime[i] = Some(result(rt, &calls[i])?);
        } else if line == "END" {
            ended = true;
        }
    }
    if !ended {
        return Err(format!("Lean stopped before the last call: {tail}"));
    }
    if !exited_ok {
        return Err(format!("Lean exited with an error: {tail}"));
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
