//! `solar-certify-diff`: every valid call of a contract through three legs that must agree byte
//! for byte (success, return or revert data, logs, final storage):
//!
//! 1. the pinned solc's bytecode on EVM2,
//! 2. solar's runtime bytecode (the bytes a certificate binds) on EVM2,
//! 3. SolidCore: solidity-lean's solc-AST front end and `SolidCore.Refinement.Source.result?`, the
//!    source side of the published statement.
//!
//! The calls are the statement's valid calls (`genericValid`): an external function's selector
//! and any words as arguments (dirty ones included), from storage covering the slots the
//! constructor writes, edge and random values, and sequences carrying storage from call to call.
//!
//! Exit status: 0 all agree, 1 a divergence, 2 the harness could not run, 3 incomplete (a
//! function without a compared call, or the front end refusing the contract). Only 0 lets a
//! certification record be written.

mod abi;
mod compile;
mod erc20_mock;
mod evm;
mod frontend;
mod lean;
mod obs;
mod report;
#[cfg(test)]
mod tests;
mod weth;

use alloy_primitives::U256;
use obs::{Call, Obs, Outcome, hex, word_hex};
use report::{
    CallDoc, ConstructStatus, DeployRun, Deployed, Deployment, Divergence, Doc, FunctionDoc, Kind,
    LeanDoc, Pipeline, Report, Reverted, SequenceResult, SequenceStep, Stopped, Verdict,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone)]
struct Opts {
    source: PathBuf,
    project_root: Option<PathBuf>,
    erc20_mock: Option<erc20_mock::Mode>,
    weth: Option<weth::Mode>,
    contract: String,
    lean_source: Option<PathBuf>,
    lean_dir: PathBuf,
    lake: PathBuf,
    solc: PathBuf,
    solc_sha256: Option<String>,
    solar: PathBuf,
    solar_options: Vec<String>,
    solar_runtime: Option<String>,
    seed: u64,
    random: usize,
    sequences: usize,
    fuel: u64,
    lean_mem_mb: u64,
    lean_timeout: u64,
    via_ir: bool,
    work: PathBuf,
    out: Option<PathBuf>,
}

fn usage() -> ! {
    eprintln!(
        "usage: solar-certify-diff check --source F.sol --contract C --lean-dir DIR --solc SOLC --solar SOLAR \\
           [--lake LAKE] [--solc-sha256 HEX] [--solar-option OPT]... [--solar-runtime HEX] [--lean-source F.sol]
           [--seed N] [--random N] [--sequences N] [--fuel N] [--lean-mem-mb N] [--lean-timeout SECS]
           [--solc-via-ir] [--project-root DIR] [--erc20-mock-paths|--erc20-mock-matrix] [--solady-weth-paths|--solady-weth-matrix] [--work DIR] [--out REPORT.json]
       solar-certify-diff corpus --list LIST.tsv --out-dir DIR --jobs N (same options; LIST rows: id, source, contract)"
    );
    std::process::exit(2)
}

fn parse(args: &[String]) -> (Opts, Vec<(String, String)>) {
    let mut o = Opts {
        source: PathBuf::new(),
        project_root: None,
        erc20_mock: None,
        weth: None,
        contract: String::new(),
        lean_source: None,
        lean_dir: PathBuf::new(),
        lake: PathBuf::from("lake"),
        solc: PathBuf::new(),
        solc_sha256: None,
        solar: PathBuf::new(),
        solar_options: vec![],
        solar_runtime: None,
        seed: 1,
        random: 6,
        sequences: 4,
        fuel: 100_000,
        lean_mem_mb: 16384,
        lean_timeout: 1800,
        via_ir: false,
        work: std::env::temp_dir().join("solar-certify-diff"),
        out: None,
    };
    let mut extra = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut v = || it.next().cloned().unwrap_or_else(|| usage());
        match a.as_str() {
            "--source" => o.source = v().into(),
            "--project-root" => o.project_root = Some(absolute(&PathBuf::from(v()))),
            "--erc20-mock-paths" | "--erc20-mock-matrix" => {
                if o.erc20_mock.is_some() || o.weth.is_some() {
                    usage();
                }
                o.erc20_mock = Some(if a == "--erc20-mock-paths" {
                    erc20_mock::Mode::Certificate
                } else {
                    erc20_mock::Mode::Matrix
                });
                continue;
            }
            "--solady-weth-paths" | "--solady-weth-matrix" => {
                if o.weth.is_some() || o.erc20_mock.is_some() {
                    usage();
                }
                o.weth = Some(if a == "--solady-weth-paths" {
                    weth::Mode::Certificate
                } else {
                    weth::Mode::Matrix
                });
                continue;
            }
            "--contract" => o.contract = v(),
            "--lean-source" => o.lean_source = Some(v().into()),
            "--lean-dir" => o.lean_dir = v().into(),
            "--lake" => o.lake = v().into(),
            "--solc" => o.solc = v().into(),
            "--solc-sha256" => o.solc_sha256 = Some(v()),
            "--solar" => o.solar = v().into(),
            "--solar-option" => o.solar_options.push(v()),
            "--solar-runtime" => o.solar_runtime = Some(v()),
            "--seed" => o.seed = v().parse().unwrap_or_else(|_| usage()),
            "--random" => o.random = v().parse().unwrap_or_else(|_| usage()),
            "--sequences" => o.sequences = v().parse().unwrap_or_else(|_| usage()),
            "--fuel" => o.fuel = v().parse().unwrap_or_else(|_| usage()),
            "--lean-mem-mb" => o.lean_mem_mb = v().parse().unwrap_or_else(|_| usage()),
            "--lean-timeout" => o.lean_timeout = v().parse().unwrap_or_else(|_| usage()),
            "--work" => o.work = v().into(),
            "--solc-via-ir" => {
                o.via_ir = true;
                continue;
            }
            "--out" => o.out = Some(v().into()),
            k if k.starts_with("--") => extra.push((k.to_string(), v())),
            _ => usage(),
        }
    }
    if o.solar_options.is_empty() {
        o.solar_options = vec!["-Ogas".into(), "--evm-version".into(), "osaka".into()];
    }
    // Every path is made absolute against the harness's own working directory: the tools run
    // in other directories (Lean in --lean-dir, the compilers next to the source), where a
    // relative path would name another file.
    for p in [&mut o.source, &mut o.lean_dir, &mut o.work] {
        *p = absolute(p);
    }
    for p in [&mut o.solc, &mut o.solar, &mut o.lake] {
        *p = absolute_program(p);
    }
    if let Some(p) = &mut o.lean_source {
        *p = absolute(p);
    }
    if let Some(p) = &mut o.out
        && p != Path::new("-")
    {
        *p = absolute(p);
    }
    (o, extra)
}

/// `p` made absolute against the current directory, without touching the filesystem.
pub(crate) fn absolute(p: &Path) -> PathBuf {
    if p.as_os_str().is_empty() || p.is_absolute() {
        return p.to_path_buf();
    }
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// A program path resolved once to the absolute file every later use hashes and runs: a path
/// with a separator is made absolute as [absolute] does; a bare name (such as the default
/// `lake`) is looked up on PATH here, the first executable file found, so nothing later resolves
/// it again (and a file of that name in the current directory is never mistaken for it). A bare
/// name PATH does not hold is kept as given and refused where it is used.
pub(crate) fn absolute_program(p: &Path) -> PathBuf {
    resolve_program(p, &std::env::var_os("PATH").unwrap_or_default())
}

/// [absolute_program] with the PATH value given.
pub(crate) fn resolve_program(p: &Path, path: &std::ffi::OsStr) -> PathBuf {
    if p.as_os_str().to_string_lossy().contains('/') {
        return absolute(p);
    }
    if p.as_os_str().is_empty() {
        return p.to_path_buf();
    }
    for dir in std::env::split_paths(path) {
        let c = absolute(&dir.join(p));
        if is_executable(&c) {
            return c;
        }
    }
    p.to_path_buf()
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The pinned solc's SHA-256, as solidity-lean's scripts/refinement/gen.sh names it.
/// Checks `--solc` against its pin (`--solc-sha256`, else the one solidity-lean's gen.sh names)
/// and returns the pin. Every command that runs solc calls it first.
fn check_solc_pin(o: &Opts) -> Result<String, String> {
    let pin = match &o.solc_sha256 {
        Some(s) => s.clone(),
        None => pinned_sha(&o.lean_dir)?,
    };
    compile::check_pin(&o.solc, &pin)?;
    Ok(pin)
}

/// Refuses a tool the option parser could not resolve to an absolute executable file: a bare
/// name PATH does not hold, or a path that names no executable.
pub(crate) fn check_tools(o: &Opts) -> Result<(), String> {
    for (flag, p) in [("--solc", &o.solc), ("--solar", &o.solar), ("--lake", &o.lake)] {
        if !p.is_absolute() || !is_executable(p) {
            return Err(format!(
                "{flag} {} is not an executable file (or not on PATH)",
                p.display()
            ));
        }
    }
    Ok(())
}

fn pinned_sha(lean_dir: &Path) -> Result<String, String> {
    let script = std::fs::read_to_string(lean_dir.join("scripts/refinement/gen.sh"))
        .map_err(|e| format!("reading scripts/refinement/gen.sh: {e}"))?;
    script
        .lines()
        .find_map(|l| l.strip_prefix("solc_sha256="))
        .map(|s| s.trim().to_string())
        .ok_or_else(|| "gen.sh names no solc_sha256".into())
}

fn call_doc(c: &Call) -> CallDoc {
    CallDoc {
        caller: (c.caller != evm::CALLER).then(|| format!("0x{:040x}", c.caller)),
        calldata: format!("0x{}", hex(&c.data)),
        value: word_hex(&c.value),
        storage: c
            .storage
            .iter()
            .map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v)))
            .collect(),
    }
}

fn sequence_step(signature: String, call: &Call, observed: &Obs) -> SequenceStep {
    SequenceStep {
        function: signature,
        call: CallDoc { caller: Some(format!("0x{:040x}", call.caller)), ..call_doc(call) },
        expected: SequenceResult {
            success: observed.success,
            output: hex(&observed.output),
            logs: observed
                .logs
                .iter()
                .map(|(topics, data)| (topics.iter().map(word_hex).collect(), hex(data)))
                .collect(),
            storage: observed
                .storage
                .iter()
                .map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v)))
                .collect(),
        },
    }
}

/// One row of the frontend run's all.json.
#[derive(serde::Serialize)]
struct FrontendEntry {
    id: String,
    report: frontend::FrontendReport,
}

/// One row of a run's list: an id, a source path and a contract name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub id: String,
    pub source: String,
    pub contract: String,
}

/// The report file an entry's id names, in the run's output directory.
pub(crate) fn report_file(id: &str) -> String {
    format!("{}.json", id.replace('/', "__"))
}

/// Files a run writes beside the per-entry reports.
const RUN_FILES: &[&str] = &["all.json", "summary.tsv"];

/// Parses a run's list. Only empty lines and lines starting with `#` are skipped: a line of only
/// whitespace or tabs is a malformed record. Every other line must be exactly three non-empty,
/// unpadded, tab-separated fields. An id is `[A-Za-z0-9._/-]` characters, with no `__` (the
/// report file stands `/` for it) and no empty, `.` or `..` path segment, and every id
/// names its own report file, distinct from the run's own files. Any other line refuses the whole
/// list, by its line number, so no listed contract is left unchecked or without its report.
pub(crate) fn parse_list(text: &str) -> Result<Vec<Row>, String> {
    let mut rows = vec![];
    let mut files = std::collections::BTreeSet::new();
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [id, source, contract] = fields[..] else {
            return Err(format!(
                "line {}: {} tab-separated fields, expected 3 (id, source, contract)",
                n + 1,
                fields.len()
            ));
        };
        if let Some(which) = [("id", id), ("source", source), ("contract", contract)]
            .iter()
            .find(|(_, v)| v.trim().is_empty() || v.trim() != *v)
            .map(|(k, _)| *k)
        {
            return Err(format!("line {}: the {which} field is empty or padded", n + 1));
        }
        if let Err(why) = check_id(id) {
            return Err(format!("line {}: id {id:?} {why}", n + 1));
        }
        // Compared without case: on a case-insensitive volume Foo.json and foo.json are one file.
        let file = report_file(id);
        let key = file.to_ascii_lowercase();
        if RUN_FILES.contains(&key.as_str()) || !files.insert(key) {
            return Err(format!(
                "line {}: id {id} names report file {file}, which is taken",
                n + 1
            ));
        }
        rows.push(Row { id: id.into(), source: source.into(), contract: contract.into() });
    }
    Ok(rows)
}

fn check_id(id: &str) -> Result<(), &'static str> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-')) {
        return Err("has a character outside [A-Za-z0-9._/-]");
    }
    if id.contains("__") {
        return Err("contains __, which the report file name stands for /");
    }
    if id.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Err("has an empty, . or .. path segment");
    }
    Ok(())
}

/// Reads and parses a run's list, or exits 2 before checking anything.
fn read_list(path: &str) -> Vec<Row> {
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| format!("reading {path}: {e}"))
        .and_then(|t| parse_list(&t).map_err(|e| format!("{path}: {e}")));
    match parsed {
        Ok(rows) => rows,
        Err(e) => {
            eprintln!("solar-certify-diff: the list is refused: {e}");
            std::process::exit(2);
        }
    }
}

/// The exit status of a run over many entries: 2 if any errored, else 1 if any diverged, else 3
/// if any is incomplete or there are none, else 0. A divergence is never masked by an incomplete
/// entry, and an empty list never passes.
pub(crate) fn exit_status(verdicts: &[Verdict]) -> i32 {
    let has = |v| verdicts.contains(&v);
    if has(Verdict::Error) {
        2
    } else if has(Verdict::Diverge) {
        1
    } else if verdicts.is_empty() || has(Verdict::Incomplete) {
        3
    } else {
        0
    }
}

/// How one call's legs compare.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CallCheck {
    /// solar's bytes stopped on a resource limit: not compared, as the statement allows.
    SolarResource,
    /// solc's bytecode stopped on a resource limit while solar's bytes and SolidCore agree: with no
    /// completed solc result this is not agreement, so the call is neither compared nor counted.
    SolcResource,
    /// All three legs completed with the same observable (and the runtime-only route too, where
    /// it is compared).
    Agree,
    /// The legs differ, as these kinds say.
    Diverge(Vec<Kind>),
}

/// Compares one call's legs: solc on an EVM, solar on an EVM, SolidCore's statement route and,
/// with `runtime_route`, SolidCore's runtime-only route.
pub(crate) fn compare_call(
    solc: &Outcome,
    solar: &Outcome,
    solidcore: &Outcome,
    runtime: &Outcome,
    runtime_route: bool,
) -> CallCheck {
    if matches!(solar, Outcome::Resource(_)) {
        return CallCheck::SolarResource;
    }
    let solc_done = !matches!(solc, Outcome::Resource(_));
    let mut kinds = vec![];
    if matches!(solidcore, Outcome::NoResult) {
        kinds.push(Kind::SolidcoreNoResult);
    } else {
        if solc_done && solc != solidcore {
            kinds.push(Kind::SolcVsSolidcore);
        }
        if solar != solidcore {
            kinds.push(Kind::SolarVsSolidcore);
        }
    }
    if solc_done && solc != solar {
        kinds.push(Kind::SolcVsSolar);
    }
    if runtime_route && runtime != solidcore {
        kinds.push(Kind::SolidcoreRuntimeVsSolidcore);
    }
    match (kinds.is_empty(), solc_done) {
        (false, _) => CallCheck::Diverge(kinds),
        (true, true) => CallCheck::Agree,
        (true, false) => CallCheck::SolcResource,
    }
}

fn storage_pairs(m: &std::collections::BTreeMap<U256, U256>) -> Vec<(U256, U256)> {
    m.iter().map(|(k, v)| (*k, *v)).collect()
}

/// The whole check of one contract. Returns the report and its exit status.
fn check(o: &Opts) -> (Doc, i32) {
    match check_inner(o) {
        Ok(r) => r,
        Err(error) => (
            Doc::Stopped(Stopped {
                contract: o.contract.clone(),
                source: o.source.clone(),
                verdict: Verdict::Error,
                error,
                functions: None,
            }),
            2,
        ),
    }
}

fn check_inner(o: &Opts) -> Result<(Doc, i32), String> {
    let pin = check_solc_pin(o)?;
    let source = o.source.canonicalize().map_err(|e| format!("{}: {e}", o.source.display()))?;
    let project_root = o
        .project_root
        .as_ref()
        .map(|root| root.canonicalize())
        .transpose()
        .map_err(|e| format!("project root: {e}"))?;
    let solc = compile::solc(&o.solc, &source, &o.contract, o.via_ir, project_root.as_deref())?;
    let fns = abi::functions(&solc.abi, &solc.hashes)?;
    let ctor =
        abi::constructor(&solc.abi).map_err(|e| format!("the constructor's parameters: {e}"))?;
    let solar =
        compile::solar(&o.solar, &source, &o.contract, &o.solar_options, project_root.as_deref())?;
    let solar_runtime = match &o.solar_runtime {
        Some(h) => obs::unhex(h)?,
        None => solar.runtime.clone(),
    };
    let lean_src = o.lean_source.clone().unwrap_or(source.clone());
    let lean_src = lean_src.canonicalize().map_err(|e| format!("{}: {e}", lean_src.display()))?;
    let body = match lean::import(&o.lean_dir, &o.solc, &lean_src, &o.contract) {
        Ok(b) => b,
        Err(e) => {
            return Ok((
                Doc::Stopped(Stopped {
                    contract: o.contract.clone(),
                    source,
                    verdict: Verdict::Incomplete,
                    error: e,
                    functions: Some(fns.iter().map(|f| f.signature.clone()).collect()),
                }),
                3,
            ));
        }
    };

    // Deployments: with no constructor parameters, one; otherwise all-zero and random clean
    // argument lists. The statement's source side constructs with no arguments and then takes the
    // call's storage, which covers every slot the deployment writes, so each deployment's storage
    // is a starting storage of valid calls.
    let mut rng = abi::Rng(o.seed);
    let ctor_args: Vec<Vec<abi::Arg>> = if ctor.is_empty() {
        vec![vec![]]
    } else {
        let mut l = abi::arg_lists(&ctor, 1, &mut rng);
        l.truncate(3);
        l
    };
    let mut deployments = vec![];
    for args in &ctor_args {
        let mut init = solc.bin.clone();
        init.extend(abi::encode(args));
        let mut sinit = solar.bin.clone();
        sinit.extend(abi::encode(args));
        let a = evm::deploy(&init)?;
        let b = evm::deploy(&sinit)?;
        deployments.push((args.clone(), a, b));
    }
    let deployed: Vec<&(Vec<abi::Arg>, evm::Deployed, evm::Deployed)> =
        deployments.iter().filter(|d| d.1.returned).collect();
    let Some(first) = deployed.first() else {
        return Err("solc's constructor reverts on every argument list tried".into());
    };
    let solc_runtime = first.1.runtime.clone();
    for d in &deployed {
        if d.1.runtime != solc_runtime {
            return Err("solc's runtime code depends on the constructor's arguments (immutables): outside the statement, which binds one code".into());
        }
    }

    // The constructor's words for the source side: none without constructor parameters.
    let ws_of = |args: &[abi::Arg]| -> Result<Option<Vec<U256>>, String> {
        if ctor.is_empty() {
            return Ok(None);
        }
        args.iter()
            .map(|a| match a {
                abi::Arg::W(w) => Ok(*w),
                _ => Err("a dynamic constructor argument: SolidCore's deployment takes words"
                    .to_string()),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    };
    let mut calls: Vec<(String, Call, Option<Vec<U256>>)> = vec![];
    let usable: Vec<(&abi::Function, Vec<abi::Param>)> =
        fns.iter().filter_map(|f| f.params.clone().ok().map(|p| (f, p))).collect();
    let mut starts: Vec<(Vec<(U256, U256)>, Option<Vec<U256>>)> = vec![];
    for d in &deployed {
        let ws = ws_of(&d.0)?;
        let s0 = storage_pairs(&d.1.storage);
        let mut slots: Vec<U256> = d.1.storage.keys().cloned().collect();
        for k in 0..4u64 {
            if !slots.contains(&U256::from(k)) {
                slots.push(U256::from(k));
            }
        }
        let s_small: Vec<(U256, U256)> =
            slots.iter().map(|k| (*k, U256::from(rng.below(1000)))).collect();
        let s_wide: Vec<(U256, U256)> = slots.iter().map(|k| (*k, rng.word())).collect();
        let s_high: Vec<(U256, U256)> =
            slots.iter().map(|k| (*k, U256::MAX - U256::from(rng.below(4)))).collect();
        starts.push((s0.clone(), ws.clone()));
        for f in fns.iter().filter(|_| o.erc20_mock.is_none() && o.weth.is_none()) {
            let Ok(params) = &f.params else { continue };
            let lists = abi::arg_lists(params, o.random, &mut rng);
            for a in &lists {
                for s in [&s0, &s_small, &s_wide, &s_high] {
                    calls.push((f.signature.clone(), abi::call(f, a, U256::ZERO, s), ws.clone()));
                }
            }
            calls.push((
                f.signature.clone(),
                abi::call(f, &lists[0], U256::from(1), &s0),
                ws.clone(),
            ));
            if f.payable {
                calls.push((
                    f.signature.clone(),
                    abi::call(f, &lists[0], U256::from(1000), &s_small),
                    ws.clone(),
                ));
            }
        }
    }
    let mut legs_solc: Vec<Outcome> = vec![];
    for (_, c, _) in &calls {
        legs_solc.push(evm::run(&solc_runtime, c)?);
    }
    for n in 0..if o.erc20_mock.is_some() || o.weth.is_some() { 0 } else { o.sequences } {
        if usable.is_empty() {
            break;
        }
        let (s0, ws) = &starts[n % starts.len()];
        let mut st = s0.clone();
        for _ in 0..6 {
            let (f, params) = &usable[rng.below(usable.len() as u64) as usize];
            let lists = abi::arg_lists(params, 2, &mut rng);
            let a = &lists[rng.below(lists.len() as u64) as usize];
            let c = abi::call(f, a, U256::ZERO, &st);
            let r = evm::run(&solc_runtime, &c)?;
            if let Outcome::Done(ob) = &r {
                if ob.success {
                    st = storage_pairs(&ob.storage);
                    for (k, _) in s0 {
                        if !ob.storage.contains_key(k) {
                            st.push((*k, U256::ZERO));
                        }
                    }
                }
            }
            calls.push((format!("{} (sequence)", f.signature), c, ws.clone()));
            legs_solc.push(r);
        }
    }
    let mut sequence = vec![];
    if let Some(mode) = o.erc20_mock {
        if o.contract != "ERC20Mock" || !ctor.is_empty() {
            return Err("ERC20Mock paths require the zero-argument ERC20Mock deployment".into());
        }
        for (signature, call, observed) in
            erc20_mock::run(mode, &fns, &solc_runtime, storage_pairs(&first.1.storage))?
        {
            sequence.push(sequence_step(signature.clone(), &call, &observed));
            calls.push((signature, call, None));
            legs_solc.push(Outcome::Done(observed));
        }
    }
    if let Some(mode) = o.weth {
        if o.contract != "WETH" || !ctor.is_empty() {
            return Err("Solady WETH paths require the zero-argument WETH deployment".into());
        }
        for (signature, call, observed) in
            weth::run(mode, &fns, &solc_runtime, storage_pairs(&first.1.storage))?
        {
            sequence.push(sequence_step(signature.clone(), &call, &observed));
            calls.push((signature, call, None));
            legs_solc.push(Outcome::Done(observed));
        }
    }
    let mut legs_solar = vec![];
    for (_, c, _) in &calls {
        legs_solar.push(evm::run(&solar_runtime, c)?);
    }
    // Lean evaluates only the calls that are compared: not those on which solar's bytes stop on a
    // resource limit (a loop the EVM cannot finish would otherwise run SolidCore to its fuel).
    let sent: Vec<usize> =
        (0..calls.len()).filter(|&i| !matches!(legs_solar[i], Outcome::Resource(_))).collect();
    let with_ws: Vec<(Call, Option<Vec<U256>>)> =
        sent.iter().map(|&i| (calls[i].1.clone(), calls[i].2.clone())).collect();
    let only: Vec<Call> = sent.iter().map(|&i| calls[i].1.clone()).collect();
    // Each list of constructor words once: Lean prints one deployment per list asked for.
    let mut ctor_words: Vec<Vec<U256>> = vec![];
    for w in starts.iter().filter_map(|(_, w)| w.clone()) {
        if !ctor_words.contains(&w) {
            ctor_words.push(w);
        }
    }
    let src = lean::file(&body, &o.contract, o.fuel, &with_ws, &ctor_words);
    let work = o.work.join(&o.contract);
    let mut lrun = lean::run(
        &o.lean_dir,
        &o.lake,
        &work,
        &src,
        &only,
        &ctor_words,
        o.lean_mem_mb,
        Duration::from_secs(o.lean_timeout),
    )?;
    let mut results = vec![Outcome::NoResult; calls.len()];
    let mut runtime = vec![Outcome::NoResult; calls.len()];
    for (j, &i) in sent.iter().enumerate() {
        results[i] = lrun.results[j].clone();
        runtime[i] = lrun.runtime[j].clone();
    }
    lrun.results = results;
    lrun.runtime = runtime;

    // Compare. A leg stopped by a resource limit is left out of that call; with solar's bytes
    // stopped so, the call is not compared at all (the statement allows that failure).
    let mut divergences = vec![];
    let mut compared = 0usize;
    let mut skipped_resource = 0usize;
    let mut solc_resource = 0usize;
    let mut skipped_solc = 0usize;
    let mut per_fn: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for (i, (sig, c, _)) in calls.iter().enumerate() {
        let (a, b, l) = (&legs_solc[i], &legs_solar[i], &lrun.results[i]);
        let rt = &lrun.runtime[i];
        let key = sig.trim_end_matches(" (sequence)").to_string();
        let e = per_fn.entry(key).or_default();
        e.0 += 1;
        if matches!(a, Outcome::Resource(_)) {
            solc_resource += 1;
        }
        // The runtime code alone (the loop route's source side) is compared where the contract
        // has no constructor parameters: with them, it lacks the deployment's other state.
        let kinds = match compare_call(a, b, l, rt, ctor.is_empty()) {
            CallCheck::SolarResource => {
                skipped_resource += 1;
                continue;
            }
            CallCheck::SolcResource => {
                skipped_solc += 1;
                continue;
            }
            CallCheck::Agree => {
                compared += 1;
                e.1 += 1;
                continue;
            }
            CallCheck::Diverge(kinds) => {
                compared += 1;
                e.1 += 1;
                kinds
            }
        };
        divergences.push(Divergence {
            index: i,
            function: sig.clone(),
            kinds,
            call: call_doc(c),
            solc: a.render(),
            solar: b.render(),
            solidcore: l.render(),
            solidcore_runtime: rt.render(),
        });
    }
    let render_st = |m: &std::collections::BTreeMap<U256, U256>| {
        m.iter().map(|(k, v)| format!("{}:{}", word_hex(k), word_hex(v))).collect::<Vec<_>>()
    };
    let deploy_solidcore = match &lrun.deploy {
        lean::Deploy::Returned(m) => Some(m.clone()),
        _ => None,
    };
    let mut deploy_div = vec![];
    let mut deploy_rows = vec![];
    for (args, a, b) in &deployments {
        let mut kinds = vec![];
        if a.returned != b.returned || a.storage != b.storage {
            kinds.push(Kind::SolcVsSolar);
        }
        // SolidCore's construction: with no constructor parameters the statement's
        // (`Source.result?`), otherwise `Source.deployArgs?` on the same words.
        let sc = if ctor.is_empty() {
            deploy_solidcore.clone()
        } else {
            let key = ws_of(args).ok().flatten().map(|w| lean::ctor_key(&w));
            match key.and_then(|k| lrun.deploy_args.get(&k).cloned()) {
                Some(lean::Deploy::Returned(m)) => Some(m),
                _ => None,
            }
        };
        if a.returned && sc.as_ref() != Some(&a.storage) {
            kinds.push(Kind::SolcVsSolidcore);
        }
        deploy_div.extend(kinds.iter().cloned());
        let state = |d: &evm::Deployed| {
            if d.returned {
                Deployed::Storage(render_st(&d.storage))
            } else {
                Deployed::Reverted(Reverted::Reverted)
            }
        };
        deploy_rows.push(DeployRun {
            args: format!("0x{}", hex(&abi::encode(args))),
            solc: state(a),
            solar: state(b),
            divergences: kinds,
        });
    }
    let mut fn_reports = vec![];
    let mocked = o.erc20_mock.is_some() || o.weth.is_some();
    let scoped = fns.iter().filter(|f| !mocked || per_fn.contains_key(&f.signature));
    for f in scoped.clone() {
        let (n, c) = per_fn.get(&f.signature).cloned().unwrap_or((0, 0));
        fn_reports.push(FunctionDoc {
            signature: f.signature.clone(),
            calls: n,
            compared: c,
            uncovered: f.params.as_ref().err().cloned(),
        });
    }
    let incomplete: Vec<String> = scoped
        .filter(|f| per_fn.get(&f.signature).map(|x| x.1).unwrap_or(0) == 0)
        .map(|f| f.signature.clone())
        .collect();
    let verdict = if !divergences.is_empty() || !deploy_div.is_empty() {
        Verdict::Diverge
    } else if !incomplete.is_empty() || compared == 0 || (mocked && compared != calls.len()) {
        Verdict::Incomplete
    } else {
        Verdict::Agree
    };
    let code = match verdict {
        Verdict::Agree => 0,
        Verdict::Diverge => 1,
        _ => 3,
    };
    let report = Report {
        engine: "evm2".into(),
        contract: o.contract.clone(),
        source_sha256: compile::sha256_file(&source)?,
        source,
        solidcore_source: lean_src,
        solc_sha256: pin,
        solc_pipeline: if o.via_ir { Pipeline::ViaIr } else { Pipeline::Legacy },
        solar_runtime_sha256: hex(&<sha2::Sha256 as sha2::Digest>::digest(&solar_runtime)),
        solar_runtime_overridden: o.solar_runtime.is_some(),
        solar_deployed_runtime_matches: deployed.iter().all(|d| d.2.runtime == solar_runtime),
        seed: o.seed,
        fuel: o.fuel,
        calls: calls.len(),
        compared,
        skipped_resource_limit: skipped_resource,
        skipped_solc_resource_limit: skipped_solc,
        solc_resource_limited: solc_resource,
        functions: fn_reports,
        incomplete_functions: incomplete,
        sequence,
        deployment: Deployment {
            solidcore: deploy_solidcore.as_ref().map(render_st),
            solidcore_status: match &lrun.deploy {
                lean::Deploy::Returned(_) => ConstructStatus::Returned,
                lean::Deploy::Failed => ConstructStatus::Failed,
                lean::Deploy::NoResult => ConstructStatus::None,
            },
            runs: deploy_rows,
            divergences: deploy_div,
        },
        divergences,
        lean: LeanDoc {
            secs: lrun.secs,
            peak_rss_kb: lrun.peak_rss_kb,
            memory_cap_mb: o.lean_mem_mb,
            timeout_secs: o.lean_timeout,
            log: lrun.log_tail,
        },
        verdict,
    };
    Ok((Doc::Ran(Box::new(report)), code))
}

/// A new directory under `root` that no other invocation uses: `create_dir` is atomic and fails on
/// a name that exists, so two runs sharing a work root never share a scratch directory.
pub(crate) fn fresh_dir(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("creating {}: {e}", root.display()))?;
    let pid = std::process::id();
    for n in 0..10_000u32 {
        let d = root.join(format!("run-{pid}-{n}"));
        match std::fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("creating {}: {e}", d.display())),
        }
    }
    Err(format!("no free scratch directory under {}", root.display()))
}

/// The frontend command: its exit status.
pub(crate) fn run_frontend(o: &Opts, extra: &[(String, String)]) -> i32 {
    // The same compiler pin as check: the solc whose AST is compared is the pinned one.
    if let Err(e) = check_solc_pin(o) {
        eprintln!("solar-certify-diff: {e}");
        return 2;
    }
    let get = |k: &str| extra.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    let list = get("--list").unwrap_or_else(|| usage());
    let out_dir = PathBuf::from(get("--out-dir").unwrap_or_else(|| usage()));
    std::fs::create_dir_all(&out_dir).unwrap();
    let jobs: usize = get("--jobs").and_then(|j| j.parse().ok()).unwrap_or(4);
    let rows: Vec<(usize, Row)> = read_list(&list).into_iter().enumerate().collect();
    let queue = std::sync::Mutex::new(rows);
    let done = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().pop();
                    let Some((n, row)) = next else { break };
                    let cfg = frontend::LeanCfg {
                        lake: &o.lake,
                        work: o.work.join(format!("fe-{n:03}")),
                        mem_mb: o.lean_mem_mb,
                        timeout: Duration::from_secs(o.lean_timeout),
                    };
                    let r = frontend::check(
                        &o.lean_dir,
                        &o.solc,
                        &o.solar,
                        Path::new(&row.source),
                        &row.contract,
                        &cfg,
                    );
                    eprintln!(
                        "{}: {} ast {} importer same={}",
                        row.id,
                        r.verdict.as_str(),
                        r.ast_mismatches.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
                        r.importer.as_ref().is_some_and(|i| i.same)
                    );
                    std::fs::write(
                        out_dir.join(report_file(&row.id)),
                        serde_json::to_string_pretty(&r).unwrap(),
                    )
                    .unwrap();
                    done.lock().unwrap().push((n, FrontendEntry { id: row.id, report: r }));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|d| d.0);
    let verdicts: Vec<Verdict> = done.iter().map(|d| d.1.report.verdict).collect();
    let all: Vec<FrontendEntry> = done.into_iter().map(|d| d.1).collect();
    std::fs::write(out_dir.join("all.json"), serde_json::to_string_pretty(&all).unwrap()).unwrap();
    exit_status(&verdicts)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };
    let (mut o, extra) = parse(&args[1..]);
    if let Err(e) = check_tools(&o) {
        eprintln!("solar-certify-diff: {e}");
        std::process::exit(2);
    }
    // Every invocation works in its own scratch directory under --work.
    o.work = match fresh_dir(&o.work) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("solar-certify-diff: {e}");
            std::process::exit(2);
        }
    };
    match cmd.as_str() {
        "check" => {
            if o.source.as_os_str().is_empty() || o.contract.is_empty() {
                usage()
            }
            let (report, code) = check(&o);
            let text = serde_json::to_string_pretty(&report).unwrap();
            let report_stdout = o.out.as_deref() == Some(Path::new("-"));
            match &o.out {
                Some(_) if report_stdout => println!("{text}"),
                Some(p) => std::fs::write(p, &text).expect("writing the report"),
                None => {}
            }
            match report.ran() {
                Some(r) => eprintln!(
                    "{}: {} ({} calls, {} compared, {} divergences)",
                    o.contract,
                    r.verdict.as_str(),
                    r.calls,
                    r.compared,
                    r.divergences.len()
                ),
                None => eprintln!(
                    "{}: {} ({})",
                    o.contract,
                    report.verdict().as_str(),
                    report.error().unwrap_or("")
                ),
            }
            if code == 0 && !report_stdout {
                println!("DIFF-AGREE {}", o.contract);
            }
            std::process::exit(code);
        }
        "corpus" => {
            let get = |k: &str| extra.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
            let list = get("--list").unwrap_or_else(|| usage());
            let out_dir = PathBuf::from(get("--out-dir").unwrap_or_else(|| usage()));
            let jobs: usize = get("--jobs").and_then(|j| j.parse().ok()).unwrap_or(4);
            std::fs::create_dir_all(&out_dir).unwrap();
            let rows = read_list(&list);
            let queue = std::sync::Mutex::new(
                rows.into_iter()
                    .map(|r| (r.id, r.source, r.contract))
                    .enumerate()
                    .collect::<Vec<_>>(),
            );
            let results = std::sync::Mutex::new(vec![]);
            std::thread::scope(|s| {
                for _ in 0..jobs {
                    s.spawn(|| {
                        loop {
                            let next = queue.lock().unwrap().pop();
                            let Some((n, (id, src, contract))) = next else { break };
                            let mut oo = o.clone();
                            oo.source = src.into();
                            oo.contract = contract.clone();
                            oo.work = o.work.join(format!("{n:03}"));
                            let (report, code) = check(&oo);
                            let file = out_dir.join(report_file(&id));
                            std::fs::write(&file, serde_json::to_string_pretty(&report).unwrap())
                                .unwrap();
                            eprintln!("{id}: {}", report.verdict().as_str());
                            results.lock().unwrap().push((id, code, report));
                        }
                    });
                }
            });
            let mut rs = results.into_inner().unwrap();
            rs.sort_by(|a, b| a.0.cmp(&b.0));
            let mut tsv = String::from(
                "id\tcontract\tverdict\tcalls\tcompared\tdivergences\tlean_secs\tpeak_rss_kb\terror\n",
            );
            for (id, _, r) in &rs {
                let ran = r.ran();
                let opt = |v: Option<String>| v.unwrap_or_default();
                tsv.push_str(&format!(
                    "{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    r.contract(),
                    r.verdict().as_str(),
                    opt(ran.map(|x| x.calls.to_string())),
                    opt(ran.map(|x| x.compared.to_string())),
                    opt(ran.map(|x| x.divergences.len().to_string())),
                    opt(ran.map(|x| x.lean.secs.to_string())),
                    opt(ran.and_then(|x| x.lean.peak_rss_kb).map(|k| k.to_string())),
                    r.error()
                        .unwrap_or("")
                        .replace(['\t', '\n'], " ")
                        .chars()
                        .take(300)
                        .collect::<String>(),
                ));
            }
            std::fs::write(out_dir.join("summary.tsv"), tsv).unwrap();
            let verdicts: Vec<Verdict> = rs.iter().map(|r| r.2.verdict()).collect();
            std::process::exit(exit_status(&verdicts));
        }
        "frontend" => std::process::exit(run_frontend(&o, &extra)),
        _ => usage(),
    }
}
