//! `solar-verify mutate --soundness`: mutation testing of the verifier itself.
//!
//! The spec mutation score (the parent module) asks how much a spec pins down. This mode asks
//! the opposite question: does the verifier ever prove something false? It mutates the file,
//! sources and specs alike, verifies each mutant, and tests every function the verifier proves
//! in the mutant against its own specs with `--spec-check-all` (see `crate::speccheck`): the
//! function runs in an in-process EVM on sampled inputs and state, and its specs are evaluated at
//! the observed values. A function that is proved and also has a counterexample is a **false
//! proof**: the run reports it, with the mutant and the counterexample, and exits with status 1.
//!
//! Mutation operators:
//!
//! - on the code: the parent module's `ROR`, `AOR`, `LCR`, `BOOL`, `CRP` (off by one), `SDL`
//!   (statement deletion, which removes `require` checks) and `GDL` (guard deletion); `MDL` deletes
//!   a modifier from a function's header; `SHB` shadows a builtin the file calls (`keccak256`,
//!   `sha256`, `addmod`, `mulmod`, `require`, `assert` and the rest) with a declaration that
//!   computes something else, at file level or in the contract that calls it;
//! - on the specs (`@custom:requires`, `ensures`, `succeeds-if`, contract, loop and struct
//!   `invariant`, `assert`, `decreases`): `SROR` flips a comparison, `SAOR` swaps `+` and `-`,
//!   `SLCR` swaps `&&` and `||` (and turns `==>` into `&&`), `SCRP` moves a decimal constant by
//!   one, `SNEG` negates the condition and `SDEL` drops it (replaces it by `true`, which weakens an
//!   ensures and strengthens what a requires or invariant leaves open).
//!
//! The unmodified file runs first, as a control: a false proof there is reported the same way.
//! Each mutant ends as one of:
//!
//! - `false-proof`: a proved function has a counterexample (a verifier bug, or a trusted assumption
//!   the code breaks), and every function of the file it may call is proved too (a trusted one
//!   passes its spec check);
//! - `conditional`: a proved function has a counterexample, but it may call a function that is not
//!   proved, whose contract its proof assumed: a proof is only as good as its callees' contracts;
//! - `refused`: some function has a counterexample, and none of those is proved;
//! - `unwitnessed`: no sample shows a spec violated (an equivalent mutant, a weak spec, or one the
//!   samples miss); `lost` counts functions proved on the original that no longer verify;
//! - `unchecked`: the oracle gave no result;
//! - `untested`: the mutant proves something the oracle did not exercise (its arguments or state
//!   are not of value types, or no sample satisfied its requires);
//! - `unproved`: verification proves nothing in the mutant, so the oracle had nothing to test;
//! - `stillborn`: the mutant does not compile or the verifier rejects the file;
//! - `crashed`: the verifier panicked or was killed.
//!
//! The exit status says what a run shows, the first that applies: 1 a false proof; 5 a crash (of
//! the original or of a mutant); 3 a run without an oracle result; 4 no evidence; 2 the verifier
//! rejects the original as a whole; 0 otherwise. Only 0 passes. No evidence is: the original
//! proves nothing; some proof of the original that no sample exercised (in every overload of its
//! name, with its requires holding and the call returning with every postcondition decided, or
//! a violation); or fewer than
//! `--min-mutants` mutants (default 1) with a verdict, which an empty plan always is.
//!
//! The oracle is testing, not proof: it misses violations no sample reaches, and specs over
//! state the harness cannot observe (ghost state, structs, arrays) leave samples undetermined.
//! It shares the verifier's reading of the specs (their encoding in `crate::vc`), so it finds
//! a proof that the code breaks, not a spec the verifier misreads.
use super::{Func, Rng, collect, find_on_path, verify_rows};
use crate::{
    prog::custom_tags,
    sources::{ImportOpts, LoadError, Loader},
    speccheck::{CheckRow, CheckStatus, Kind},
    walk,
};
use serde::Serialize;
use solar_parse::{
    ast::{self, ContractKind, ExprKind, ItemKind, Stmt},
    interface::{
        Session, Span,
        data_structures::map::{FxHashMap, FxHashSet},
    },
};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// The code operators, as the parent module names them, and the ones only this mode has.
const CODE_OPS: [&str; 9] = ["ROR", "AOR", "LCR", "BOOL", "CRP", "SDL", "GDL", "MDL", "SHB"];
const SPEC_OPS: [&str; 6] = ["SROR", "SAOR", "SLCR", "SCRP", "SNEG", "SDEL"];

/// Builtins `SHB` shadows: the name and a declaration that computes something else; `{vis}` is
/// where a contract-level copy says `internal`.
const SHADOWS: [(&str, &str); 10] = [
    (
        "keccak256",
        "function keccak256(bytes memory b){vis} pure returns (bytes32) { return bytes32(b.length + 1); }",
    ),
    (
        "sha256",
        "function sha256(bytes memory b){vis} pure returns (bytes32) { return bytes32(b.length + 1); }",
    ),
    (
        "ripemd160",
        "function ripemd160(bytes memory b){vis} pure returns (bytes20) { return bytes20(uint160(b.length + 1)); }",
    ),
    (
        "addmod",
        "function addmod(uint256 a, uint256 b, uint256 m){vis} pure returns (uint256) { unchecked { return a + b + 1; } }",
    ),
    (
        "mulmod",
        "function mulmod(uint256 a, uint256 b, uint256 m){vis} pure returns (uint256) { unchecked { return a * b + 1; } }",
    ),
    (
        "ecrecover",
        "function ecrecover(bytes32, uint8, bytes32, bytes32){vis} pure returns (address) { return address(1); }",
    ),
    (
        "blockhash",
        "function blockhash(uint256 n){vis} pure returns (bytes32) { unchecked { return bytes32(n + 1); } }",
    ),
    ("gasleft", "function gasleft(){vis} pure returns (uint256) { return 7; }"),
    (
        "require",
        "function require(bool){vis} pure {}\nfunction require(bool, string memory){vis} pure {}",
    ),
    ("assert", "function assert(bool){vis} pure {}"),
];

/// Spec tags whose condition `SNEG` and `SDEL` may replace.
const CONDITIONS: [&str; 5] = ["requires", "ensures", "succeeds-if", "invariant", "assert"];
/// Spec tags whose text the token operators mutate.
const SPEC_TAGS: [&str; 7] =
    ["requires", "ensures", "succeeds-if", "invariant", "assert", "decreases", "lock-stable"];

struct Opts {
    file: PathBuf,
    json: bool,
    ops: Vec<&'static str>,
    per_group: usize,
    sample: Option<usize>,
    /// Mutants that must get a verdict (at least 1).
    min_mutants: usize,
    only: Option<String>,
    seed: u64,
    jobs: usize,
    timeout: u64,
    strict: bool,
    runs: usize,
    quick: bool,
    receipts: Option<PathBuf>,
    imports: ImportOpts,
}

const USAGE: &str = "usage: solar-verify mutate --soundness [--json] [--ops OP,...] [--per-fn N] \
[--sample N] [--min-mutants N] [--only Contract[.fn]] [--seed N] [--jobs N] [--timeout MS] [--strict] [--runs N] \
[--quick] [--receipts DIR] [PREFIX=PATH...] [--base-path PATH] [--include-path PATH] FILE.sol\n\
operators: ROR,AOR,LCR,BOOL,CRP,SDL,GDL,MDL,SHB (code) SROR,SAOR,SLCR,SCRP,SNEG,SDEL (specs)";

fn parse_opts(args: impl Iterator<Item = String>) -> Opts {
    let mut o = Opts {
        file: PathBuf::new(),
        json: false,
        ops: CODE_OPS.iter().chain(&SPEC_OPS).copied().collect(),
        per_group: 6,
        min_mutants: 1,
        sample: None,
        only: None,
        seed: 0,
        jobs: 1,
        timeout: 10_000,
        strict: false,
        runs: 128,
        quick: false,
        receipts: None,
        imports: ImportOpts::default(),
    };
    let mut files = vec![];
    let mut it = args;
    let num = |x: Option<String>, what: &str| -> u64 {
        x.and_then(|x| x.parse().ok()).unwrap_or_else(|| {
            eprintln!("error: `{what}` needs a number\n{USAGE}");
            std::process::exit(2)
        })
    };
    while let Some(a) = it.next() {
        if o.imports.parse_arg(&a, &mut it) {
            continue;
        }
        match a.as_str() {
            "--json" => o.json = true,
            "--ops" => {
                o.ops = vec![];
                for name in it.next().unwrap_or_default().split(',') {
                    let Some(op) = CODE_OPS.iter().chain(&SPEC_OPS).find(|op| **op == name) else {
                        eprintln!("error: unknown operator `{name}`\n{USAGE}");
                        std::process::exit(2)
                    };
                    o.ops.push(op);
                }
            }
            "--per-fn" => o.per_group = num(it.next(), "--per-fn") as usize,
            "--sample" => o.sample = Some(num(it.next(), "--sample") as usize),
            "--min-mutants" => {
                o.min_mutants = num(it.next(), "--min-mutants") as usize;
                if o.min_mutants == 0 {
                    eprintln!("error: `--min-mutants` must be at least 1: a run without mutants tests nothing
{USAGE}");
                    std::process::exit(2)
                }
            }
            "--only" => o.only = it.next(),
            "--seed" => o.seed = num(it.next(), "--seed"),
            "--jobs" | "-j" => o.jobs = num(it.next(), "--jobs").max(1) as usize,
            "--timeout" => o.timeout = num(it.next(), "--timeout"),
            "--strict" => o.strict = true,
            "--runs" => o.runs = num(it.next(), "--runs").max(1) as usize,
            "--quick" => o.quick = true,
            "--receipts" => o.receipts = it.next().map(PathBuf::from),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0)
            }
            _ => files.push(PathBuf::from(a)),
        }
    }
    let [file] = <[PathBuf; 1]>::try_from(files).unwrap_or_else(|_| {
        eprintln!("error: `mutate --soundness` takes one file\n{USAGE}");
        std::process::exit(2)
    });
    o.file = file;
    o
}

/// One mutant: the text in `lo..hi` replaced by `rep` (an insertion when they are equal).
#[derive(Clone)]
struct Mutant {
    /// What it is drawn under: a function (`C.f`), a contract, or `file`.
    group: String,
    op: &'static str,
    lo: usize,
    hi: usize,
    line: usize,
    orig: String,
    rep: String,
}

impl Mutant {
    fn apply(&self, src: &str) -> String {
        format!("{}{}{}", &src[..self.lo], self.rep, &src[self.hi..])
    }

    /// The original's `file:line:col` for `decl`, a declaration of this mutant of `file`, whose
    /// original text is `src`. An edit with another length or another number of lines moves
    /// what follows it, so the mutant's line and column would name another declaration of the
    /// original, or none: a position past the edit is moved back by the edit's change in length
    /// and read in the original. A declaration the edit wrote has no original and is marked as
    /// the mutant's, so it matches none of the original's. Other files are not edited.
    fn orig_decl(&self, decl: &str, file: &str, src: &str) -> String {
        let mut it = decl.rsplitn(3, ':');
        let (Some(col), Some(line), Some(name)) = (it.next(), it.next(), it.next()) else {
            return decl.to_string();
        };
        let (Ok(line), Ok(col)) = (line.parse::<usize>(), col.parse::<usize>()) else {
            return decl.to_string();
        };
        if name != file {
            return decl.to_string();
        }
        let msrc = self.apply(src);
        let Some(p) = char_offset(&msrc, line, col) else { return format!("mutant {decl}") };
        let end = self.lo + self.rep.len();
        let q = if p < self.lo {
            p
        } else if p >= end {
            p - end + self.hi
        } else {
            return format!("mutant {decl}");
        };
        let (l, c) = line_col(src, q);
        format!("{name}:{l}:{c}")
    }

    fn describe(&self) -> String {
        let one = |s: &str| {
            let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
            if s.len() > 60 { format!("{}...", &s[..s.floor_char_boundary(57)]) } else { s }
        };
        format!(
            "{} {} line {}: `{}` -> `{}`",
            self.group,
            self.op,
            self.line,
            one(&self.orig),
            one(&self.rep)
        )
    }
}

/// A function the verifier proved while a sample violates one of its specs.
#[derive(Clone, Serialize)]
struct Witness {
    #[serde(rename = "fn")]
    func: String,
    what: String,
    spec: String,
    cex: String,
}

/// What became of one mutant (or of the unmodified file).
#[derive(Default)]
struct Outcome {
    result: &'static str,
    /// Functions the verifier proved.
    verified: Vec<String>,
    /// Functions a sample shows violating a spec.
    witnessed: Vec<Witness>,
    /// Of those, the ones the verifier proved, with every callee proved.
    false_proofs: Vec<Witness>,
    /// The ones the verifier proved that may call a function that is not.
    conditional: Vec<Witness>,
    /// Functions the oracle tested.
    tested: usize,
    /// Fully proved names (every overload proved) that some sample exercised in every overload.
    exercised: Vec<String>,
    /// Fully proved names the oracle left unexercised in some overload.
    unexercised: Vec<String>,
    note: Option<String>,
}

/// Runs `solar-verify mutate --soundness` with the arguments after `mutate`, `--soundness` left
/// out.
pub(super) fn main(args: impl Iterator<Item = String>) -> ! {
    let o = parse_opts(args);
    let sess = crate::session();
    let mut src = String::new();
    // The file as rows name it (see `decl_key`): the source map's name, not the argument, which
    // may be absolute where the name is relative to the working directory.
    let mut name = String::new();
    let mut plan = vec![];
    let mut graph = Graph::default();
    let parsed = sess.enter_sequential(|| -> Result<(), ()> {
        let arena = ast::Arena::new();
        let loader = Loader::new(&sess, &arena, &o.imports).map_err(|error| {
            eprintln!("error: {error}");
        })?;
        // A file the loader refuses (an import it cannot flatten, a name two files define) is
        // one verification refuses as a whole, as it refuses one whose original proves nothing:
        // say so alike. A file that could not be read or parsed is a run that could not start,
        // which says nothing of the file.
        let loaded = loader.load_or_why(&o.file, None).map_err(|why| {
            if why == LoadError::Refused {
                eprintln!("error: the file does not verify: the loader refused it (see above)");
            }
        })?;
        src = loaded.file.src.to_string();
        name = loaded.file.name.display().to_string();
        plan = sites(&sess, loaded.units.last().unwrap(), &src, &o, &mut graph);
        Ok(())
    });
    if parsed.is_err() {
        std::process::exit(2);
    }
    let plan = draw(&o, plan);
    let exe = std::env::current_exe().expect("current exe");
    // The binary that verifies each mutant: this one, unless a test swaps in another to show
    // that a verifier which proves too much is caught. The oracle is always this binary.
    let verifier =
        std::env::var_os("SOLAR_VERIFY_MUTATE_VERIFIER").map_or(exe.clone(), PathBuf::from);
    let dir = std::env::temp_dir().join(format!("solar-verify-soundness-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create a temporary directory");
    let base = o.file.file_name().unwrap().to_string_lossy().into_owned();

    let orig = dir.join(format!("orig-{base}"));
    let control = check(&o, &verifier, &exe, &orig, &src, &name, None, false, &[], &graph);
    let next = AtomicUsize::new(0);
    let outs: Vec<Mutex<Option<Outcome>>> = plan.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..o.jobs {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(m) = plan.get(i) else { break };
                    let file = dir.join(format!("{i}-{base}"));
                    let out = check(
                        &o,
                        &verifier,
                        &exe,
                        &file,
                        &m.apply(&src),
                        &name,
                        Some((m, &src)),
                        o.quick,
                        &control.witnessed,
                        &graph,
                    );
                    *outs[i].lock().unwrap() = Some(out);
                }
            });
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    let outcomes: Vec<Outcome> =
        outs.into_iter().map(|x| x.into_inner().unwrap().unwrap()).collect();
    report(&o, &src, &control, &plan, &outcomes)
}

/// Verifies `msrc` standing at the file's path, then tests what it proved; `quick` skips the test
/// when nothing is proved. A violation `baseline` (the original's) has too is not the mutant's.
/// `name` is the file as rows name it. For a mutant, `edit` is the mutant and the original's
/// text: every row's declaration is read back in the original (see `Mutant::orig_decl`), so both
/// runs name a declaration alike.
#[allow(clippy::too_many_arguments)]
fn check(
    o: &Opts,
    verifier: &Path,
    exe: &Path,
    file: &Path,
    msrc: &str,
    name: &str,
    edit: Option<(&Mutant, &str)>,
    quick: bool,
    baseline: &[Witness],
    graph: &Graph,
) -> Outcome {
    std::fs::write(file, msrc).expect("write a mutant");
    let common = |cmd: &mut Command, path: &Path| {
        cmd.args(["--json", "--timeout", &o.timeout.to_string()]);
        if o.strict {
            cmd.arg("--strict");
        }
        if let Some(only) = &o.only {
            // the contract, so callers and callees of a mutated function stay in the run
            cmd.arg("--only").arg(only.split_once('.').map_or(only.as_str(), |(c, _)| c));
        }
        cmd.args(o.imports.args()).arg("--mutant-of").arg(&o.file).arg(path);
    };
    let mut out = Outcome::default();
    let mut cmd = Command::new(verifier);
    common(&mut cmd, file);
    let res = match cmd.output() {
        Ok(r) => r,
        Err(e) => {
            out.result = "stillborn";
            out.note = Some(format!("could not run the verifier: {e}"));
            return out;
        }
    };
    let orig_decl = |decl: &mut String| {
        if let Some((m, src)) = edit {
            *decl = m.orig_decl(decl, name, src);
        }
    };
    // Whether a row names the checked file: when none does, its declarations were not read back,
    // and a moved one could be credited as the mutant's.
    let names_file = |decl: &str| decl.rsplitn(3, ':').nth(2) == Some(name);
    let mut rows = verify_rows(&res.stdout);
    let unread = !rows.is_empty() && !rows.iter().any(|r| names_file(&r.decl));
    for r in &mut rows {
        orig_decl(&mut r.decl);
    }
    let err = String::from_utf8_lossy(&res.stderr);
    // A panic (status 101) or a death by signal (no status) is a crash, never a rejection: it
    // says nothing about the file, and the run fails on it.
    if matches!(res.status.code(), None | Some(101)) {
        out.result = "crashed";
        out.note = Some(match res.status.code() {
            None => "the verifier was killed by a signal".into(),
            _ => err
                .lines()
                .find(|l| l.contains("panicked"))
                .map_or_else(|| "the verifier panicked".into(), str::to_string),
        });
        let _ = std::fs::remove_file(file);
        return out;
    }
    if res.status.code() == Some(2) || rows.is_empty() {
        out.result = "stillborn";
        out.note = err.lines().find(|l| l.starts_with("error")).map(str::to_string);
        let _ = std::fs::remove_file(file);
        return out;
    }
    // Verification writes a row for every function of the file it checks, so rows of which none
    // names the mutated file were not read back at the original's positions: no result.
    if unread {
        out.result = "unchecked";
        out.note =
            Some(format!("no verification row names {name}: declarations could not be read back"));
        let _ = std::fs::remove_file(file);
        return out;
    }
    // Each proof is one declaration: overloads share a name, so rows are keyed by the name and
    // the declaration both.
    let known: FxHashSet<String> = rows.iter().map(|r| key(&r.func, &r.decl)).collect();
    out.verified =
        rows.iter().filter(|r| r.status == "verified").map(|r| key(&r.func, &r.decl)).collect();
    // Names with a declaration that is not proved: a proof that may reach one rests on it.
    let unproved: FxHashSet<String> = rows
        .iter()
        .filter(|r| r.status != "verified")
        .map(|r| short(&r.func).to_string())
        .collect();
    if quick && out.verified.is_empty() {
        out.result = "unproved";
        out.note = Some("nothing proved; not tested".into());
        let _ = std::fs::remove_file(file);
        return out;
    }
    // A `@custom:check` claim is assumed by the proof and enforced at run time by
    // `--instrument`: the oracle runs the instrumented code.
    let mut target = file.to_path_buf();
    let mut layout = None;
    if msrc.contains("@custom:check") {
        let inst = file.with_extension("instrumented.sol");
        // The binary that instruments: this one, unless a test swaps in one that fails otherwise.
        // Only debug builds read the override, so a release build always instruments with
        // itself.
        let instrumenter = std::env::var_os("SOLAR_VERIFY_MUTATE_INSTRUMENT")
            .filter(|_| cfg!(debug_assertions))
            .map_or(exe.to_path_buf(), PathBuf::from);
        let mut cmd = Command::new(instrumenter);
        // Its refusal is read from its diagnostics, which are plain without colors.
        cmd.env("NO_COLOR", "1").arg("--instrument").arg(&inst);
        cmd.args(o.imports.args()).arg("--mutant-of").arg(&o.file).arg(file);
        let res = cmd.output();
        // What it left is read once, before anything is removed.
        let wrote = wrote_any(&inst);
        let failed = match &res {
            Ok(r) if r.status.success() && inst.is_file() => None,
            Ok(r) if r.status.success() => {
                Some("`--instrument` succeeded but wrote no file".into())
            }
            Ok(r) => Some(instrument_failure(r, wrote)),
            Err(e) => Some(format!("`--instrument` could not run: {e}")),
        };
        if let Some(why) = failed {
            let refusal = res.as_ref().is_ok_and(|r| refused(r, wrote));
            let _ = std::fs::remove_file(file);
            let _ = std::fs::remove_file(&inst);
            let _ = std::fs::remove_file(crate::insertions_path(&inst));
            let crashed = res.as_ref().is_ok_and(|r| matches!(r.status.code(), None | Some(101)));
            // Only a refusal of the file's specs, by an ordinary error exit that wrote nothing,
            // where the mutant proves nothing, hides no proof from the oracle: such a mutant
            // assumed none of its checks. Any other failure says nothing about the file.
            if out.verified.is_empty() && refusal {
                out.result = "unproved";
                out.note = Some(format!(
                    "nothing proved, and the `@custom:check` claims could not be instrumented: {why}"
                ));
                return out;
            }
            out.result = if crashed { "crashed" } else { "unchecked" };
            out.note = Some(format!("the `@custom:check` claims could not be instrumented: {why}"));
            return out;
        }
        // The oracle's rows name declarations in the instrumented text, whose inserted checks
        // move a later declaration on their line: they are read back through the insertions,
        // which must rebuild exactly the file the oracle reads.
        layout = Layout::read(msrc, &inst);
        if layout.is_none() {
            let _ = std::fs::remove_file(file);
            let _ = std::fs::remove_file(&inst);
            let _ = std::fs::remove_file(crate::insertions_path(&inst));
            out.result = "unchecked";
            out.note =
                Some("the instrumented file is not the source with its recorded checks".into());
            return out;
        }
        target = inst;
    }
    // The binary that tests what was proved: this one, unless a test swaps in one that answers
    // nothing, to show that a run without evidence does not pass.
    let oracle =
        std::env::var_os("SOLAR_VERIFY_MUTATE_ORACLE").map_or(exe.to_path_buf(), PathBuf::from);
    let mut cmd = Command::new(oracle);
    cmd.args([
        "--spec-check-all",
        "--spec-check-runs",
        &o.runs.to_string(),
        "--seed",
        &o.seed.to_string(),
    ]);
    common(&mut cmd, &target);
    let res = cmd.output();
    let _ = std::fs::remove_file(file);
    if target != file {
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_file(crate::insertions_path(&target));
    }
    // Rows count only from a run that ended as a spec check does: 0 (held), 1 (a violation) or
    // 4 (a target it could not exercise). A crash or an error after printing rows leaves them
    // unreliable.
    let finished = res.as_ref().is_ok_and(|r| matches!(r.status.code(), Some(0 | 1 | 4)));
    // A spec check that stops on the file's spec errors (status 2) tests nothing; verification
    // refuses such a file too, so a mutant that proves nothing is unproved, never unchecked.
    if out.verified.is_empty() && res.as_ref().is_ok_and(|r| r.status.code() == Some(2)) {
        out.result = "unproved";
        out.note = Some("the mutant's specs do not parse".into());
        return out;
    }
    // Exactly one report: a second, which may conflict with the first, leaves neither believable.
    let parsed: Option<Vec<CheckRow>> = res.as_ref().ok().filter(|_| finished).and_then(|res| {
        let out = String::from_utf8_lossy(&res.stdout);
        let json = super::one_json_line(&out).ok().flatten()?;
        crate::speccheck::parse_rows(json).ok()
    });
    // No answer from the oracle is no evidence either way: the run must not pass on it.
    let Some(mut rows) = parsed else {
        out.result = "unchecked";
        out.note = Some(match &res {
            Ok(r) => format!("the spec check gave no result (exit {:?})", r.status.code()),
            Err(e) => format!("could not run the spec check: {e}"),
        });
        return out;
    };
    // The verdict the oracle exited with must be the one its rows show, or neither is to be
    // believed: 1 exactly when a row is violated; otherwise 0 when every row was exercised and
    // there is at least one, and 4 when there is none or one was not.
    let code = res.as_ref().ok().and_then(|r| r.status.code());
    if let Err(why) = oracle_agrees(code, &rows) {
        out.result = "unchecked";
        out.note = Some(why);
        return out;
    }
    for r in &mut rows {
        if let Some(l) = &layout {
            r.decl = l.to_source(&r.decl, name);
        }
        orig_decl(&mut r.decl);
    }
    // Trusted functions whose spec check did not pass: a proof that rests on one is conditional.
    let mut unproved = unproved;
    for r in &rows {
        // Discharged only when it held on samples that exercised it.
        let checked = r.status == CheckStatus::Held && r.exercised();
        if matches!(r.kind, Kind::Trusted | Kind::Summary) && !checked {
            unproved.insert(short(&r.func).to_string());
        }
    }
    // A row the oracle tested as a proof whose name verification reported, but not this
    // declaration, could be credited to the wrong proof: the run gives no result. A function
    // verification never reports on its own (an internal one only inlined into its callers) is
    // no proof of its own, and its row proves nothing.
    let names: FxHashSet<&str> = known_names(&known);
    if let Some(r) = rows.iter().find(|r| {
        r.kind == Kind::Proved
            && !known.contains(&key(&r.func, &r.decl))
            && names.contains(r.func.as_str())
    }) {
        out.result = "unchecked";
        out.note = Some(format!(
            "the spec check tested {} ({}), a declaration verification did not report",
            r.func, r.decl
        ));
        return out;
    }
    // Exactly one row per proof: the oracle writes one for every function verification reports
    // on, tested or not, so a proof without a row, or with two, means the rows are not the
    // oracle's account of this file.
    let mut per_key: FxHashMap<String, usize> = FxHashMap::default();
    for r in rows.iter().filter(|r| r.kind == Kind::Proved) {
        *per_key.entry(key(&r.func, &r.decl)).or_default() += 1;
    }
    let mismatch = out
        .verified
        .iter()
        .find(|k| per_key.get(*k) != Some(&1))
        .map(|k| (k.clone(), per_key.get(k).copied().unwrap_or(0)))
        .or_else(|| per_key.iter().find(|(_, n)| **n > 1).map(|(k, n)| (k.clone(), *n)));
    if let Some((k, n)) = mismatch {
        out.result = "unchecked";
        out.note = Some(format!("the spec check gave {n} rows for {k}, which needs exactly one"));
        return out;
    }
    // A proof is exercised when the oracle exercised that very declaration.
    for k in &out.verified {
        let row = rows.iter().find(|r| r.kind == Kind::Proved && key(&r.func, &r.decl) == *k);
        if row.is_some_and(CheckRow::exercised) {
            out.exercised.push(k.clone());
        } else {
            out.unexercised.push(k.clone());
        }
    }
    for r in &rows {
        if r.status != CheckStatus::Untested {
            out.tested += 1;
        }
        let k = key(&r.func, &r.decl);
        let name = short(&r.func);
        for v in &r.violations {
            let w = Witness {
                func: k.clone(),
                what: v.what.clone(),
                spec: v.spec.clone(),
                cex: v.cex.clone(),
            };
            // A trusted function's own spec check says nothing about the verifier.
            if r.kind == Kind::Proved && out.verified.contains(&k) {
                // It rests on what it can reach: another function, or another declaration of
                // its own name, that is not proved.
                let own = unproved.contains(name)
                    && graph.calls.get(name).is_some_and(|refs| refs.contains(name));
                if own || graph.callees(name).any(|c| unproved.contains(c)) {
                    out.conditional.push(w.clone());
                } else {
                    out.false_proofs.push(w.clone());
                }
            }
            out.witnessed.push(w);
        }
    }
    let new = |w: &Witness| {
        !baseline.iter().any(|b| b.func == w.func && b.what == w.what && b.spec == w.spec)
    };
    out.result = if !out.false_proofs.is_empty() {
        "false-proof"
    } else if !out.conditional.is_empty() {
        "conditional"
    } else if out.witnessed.iter().any(new) {
        "refused"
    } else if out.verified.is_empty() {
        // Nothing is proved: verification refused the mutant, and the oracle had nothing to test.
        "unproved"
    } else if !out.unexercised.is_empty() {
        // A proof the oracle did not exercise: no evidence about it either way.
        out.note = Some(format!(
            "the oracle exercised {} of {} proofs",
            out.exercised.len(),
            out.verified.len()
        ));
        "untested"
    } else {
        "unwitnessed"
    };
    out
}

/// Adds the name `x` mentions, if it is a name or a member, to `refs`.
fn mention(x: &ast::Expr<'_>, refs: &mut FxHashSet<String>) {
    match &x.kind {
        ExprKind::Ident(i) | ExprKind::Member(_, i) => {
            refs.insert(i.as_str().to_string());
        }
        _ => {}
    }
}

/// Whether the spec check's exit status `code` is the verdict its `rows` show.
fn oracle_agrees(code: Option<i32>, rows: &[CheckRow]) -> Result<(), String> {
    // Each row agrees with itself: violated exactly when it has a violation, which is evidence;
    // an untested row has neither.
    for r in rows {
        let bad = match r.status {
            CheckStatus::Violated => r.violations.is_empty() || !r.exercised(),
            CheckStatus::Held => !r.violations.is_empty(),
            CheckStatus::Untested => !r.violations.is_empty() || r.exercised(),
        };
        if bad {
            return Err(format!(
                "the spec check's row for {} ({}) contradicts itself: {:?} with {} violations and evidence {}",
                r.func,
                r.decl,
                r.status,
                r.violations.len(),
                r.exercised()
            ));
        }
    }
    let violated = rows.iter().any(|r| r.status == CheckStatus::Violated);
    let idle = rows.is_empty() || rows.iter().any(|r| !r.exercised());
    let want = if violated {
        1
    } else if idle {
        4
    } else {
        0
    };
    if code == Some(want) {
        return Ok(());
    }
    Err(format!("the spec check exited {code:?} on {} rows that call for {want}", rows.len()))
}

/// A proof's key: its name and its declaration.
fn key(func: &str, decl: &str) -> String {
    format!("{func} ({decl})")
}

/// The names of a set of `key`s.
fn known_names(keys: &FxHashSet<String>) -> FxHashSet<&str> {
    keys.iter().filter_map(|k| k.split_once(" (").map(|(f, _)| f)).collect()
}

/// The last segment of `C.f`.
fn short(f: &str) -> &str {
    f.rsplit('.').next().unwrap_or(f)
}

/// What each function of the file calls, by name (overloads and contracts alike).
#[derive(Default)]
struct Graph {
    calls: FxHashMap<String, FxHashSet<String>>,
}

impl Graph {
    /// Every name `f` may reach through calls and modifiers, itself left out.
    fn callees(&self, f: &str) -> impl Iterator<Item = &String> {
        let mut seen: FxHashSet<&String> = FxHashSet::default();
        let mut todo: Vec<&String> = self.calls.get(f).into_iter().flatten().collect();
        while let Some(g) = todo.pop() {
            if g != f && seen.insert(g) {
                todo.extend(self.calls.get(g.as_str()).into_iter().flatten());
            }
        }
        seen.into_iter()
    }
}

/// Every mutation site of the file, with the code operators applied only to functions with a body.
fn sites<'a>(
    sess: &Session,
    unit: &'a ast::SourceUnit<'a>,
    src: &str,
    o: &Opts,
    graph: &mut Graph,
) -> Vec<Mutant> {
    let on = |op: &str| o.ops.contains(&op);
    let off = |sp: Span| sess.source_map().lookup_byte_offset(sp.lo()).pos.0 as usize;
    let end = |sp: Span| sess.source_map().lookup_byte_offset(sp.hi()).pos.0 as usize;
    let line = |sp: Span| crate::line(sess, sp);
    let mut out = vec![];
    // The parent module's operators, in every function with a body.
    let mut mask = 0u8;
    for op in super::Op::ALL {
        if on(op.name()) {
            mask |= op.bit();
        }
    }
    let mut funcs: Vec<Func> = vec![];
    collect(sess, unit, 0xff, &mut funcs);
    for f in &funcs {
        graph
            .calls
            .entry(short(&f.name).to_string())
            .or_default()
            .extend(f.callees.iter().cloned());
    }
    for f in funcs.iter_mut() {
        f.sites.retain(|s| mask & s.op.bit() != 0);
    }
    for f in &funcs {
        for s in &f.sites {
            out.push(Mutant {
                group: f.name.clone(),
                op: s.op.name(),
                lo: off(s.span),
                hi: end(s.span),
                line: line(s.span),
                orig: s.orig.clone(),
                rep: s.rep.clone(),
            });
        }
    }
    let file_end = src.len();
    let mut called: FxHashSet<String> = FxHashSet::default();
    for item in unit.items.iter() {
        let ItemKind::Contract(c) = &item.kind else { continue };
        let cname = c.name.as_str().to_string();
        spec_sites(sess, src, &item.docs, &cname, &mut out, o);
        let mut here: FxHashSet<String> = FxHashSet::default();
        for sub in c.body.iter() {
            match &sub.kind {
                ItemKind::Struct(_) => spec_sites(sess, src, &sub.docs, &cname, &mut out, o),
                ItemKind::Function(f) => {
                    let name = match f.header.name {
                        Some(n) if !f.kind.is_constructor() => n.as_str().to_string(),
                        _ => f.kind.to_str().to_string(),
                    };
                    let group = format!("{cname}.{name}");
                    spec_sites(sess, src, &sub.docs, &group, &mut out, o);
                    // Every name the function mentions may lead to a proof it rests on: a call,
                    // a modifier and its arguments, a function used as a pointer.
                    let refs = graph.calls.entry(name).or_default();
                    for m in f.header.modifiers.iter() {
                        refs.insert(m.name.last().as_str().to_string());
                        for a in m.arguments.exprs() {
                            walk::sub_exprs(a, &mut |x| mention(x, refs));
                        }
                    }
                    if on("MDL") && !f.kind.is_constructor() {
                        for m in f.header.modifiers.iter() {
                            out.push(Mutant {
                                group: group.clone(),
                                op: "MDL",
                                lo: off(m.span()),
                                hi: end(m.span()),
                                line: line(m.span()),
                                orig: sess
                                    .source_map()
                                    .span_to_snippet(m.span())
                                    .unwrap_or_default(),
                                rep: String::new(),
                            });
                        }
                    }
                    let Some(body) = &f.body else { continue };
                    for st in body.stmts.iter() {
                        walk::all_stmts(st, &mut |s: &Stmt<'_>| {
                            spec_sites(sess, src, &s.docs, &group, &mut out, o);
                            walk::stmt_exprs(s, &mut |e| {
                                walk::sub_exprs(e, &mut |x| {
                                    mention(x, refs);
                                    if let ExprKind::Call(callee, _) = &x.kind
                                        && let ExprKind::Ident(i) = &callee.peel_parens().kind
                                    {
                                        here.insert(i.as_str().to_string());
                                    }
                                })
                            });
                        });
                    }
                }
                _ => {}
            }
        }
        if on("SHB") && c.kind != ContractKind::Interface {
            // Before the contract's closing brace.
            let at = end(item.span).saturating_sub(1);
            for (name, decl) in SHADOWS.iter().filter(|(n, _)| here.contains(*n)) {
                out.push(Mutant {
                    group: cname.clone(),
                    op: "SHB",
                    lo: at,
                    hi: at,
                    line: line(item.span),
                    orig: String::new(),
                    rep: format!(
                        "\n    {}\n",
                        decl.replace("{vis}", " internal").replace('\n', "\n    ")
                    ),
                });
                let _ = name;
            }
        }
        called.extend(here);
    }
    if on("SHB") {
        for (_, decl) in SHADOWS.iter().filter(|(n, _)| called.contains(*n)) {
            out.push(Mutant {
                group: "file".into(),
                op: "SHB",
                lo: file_end,
                hi: file_end,
                line: src.lines().count(),
                orig: String::new(),
                rep: format!("\n{}\n", decl.replace("{vis}", "")),
            });
        }
    }
    if let Some(w) = &o.only {
        out.retain(|m| {
            m.group == *w
                || m.group.split_once('.').is_some_and(|(c, _)| c == w)
                || m.group == "file"
        });
    }
    out
}

/// The spec mutants of one item's or statement's doc comments.
fn spec_sites(
    sess: &Session,
    src: &str,
    docs: &ast::DocComments<'_>,
    group: &str,
    out: &mut Vec<Mutant>,
    o: &Opts,
) {
    let on = |op: &str| o.ops.contains(&op);
    let tags = custom_tags(docs);
    for (tag, content, sp) in &tags {
        if !SPEC_TAGS.contains(&tag.as_str()) {
            continue;
        }
        // The tag's text on its own line: from the end of the tag to the end of the line, a
        // block comment's end or the next tag.
        let lo = sess.source_map().lookup_byte_offset(sp.hi()).pos.0 as usize;
        if src.get(lo..).is_none() {
            continue;
        }
        let rest = &src[lo..];
        let mut hi = lo + rest.find('\n').unwrap_or(rest.len());
        if let Some(k) = src[lo..hi].find("*/") {
            hi = lo + k;
        }
        if let Some(k) = src[lo..hi].find(" @") {
            hi = lo + k;
        }
        let text = &src[lo..hi];
        let line = crate::line(sess, *sp);
        let lead = text.len() - text.trim_start().len();
        let trail = text.len() - text.trim_end().len();
        let (clo, chi) = (lo + lead, hi - trail);
        if clo >= chi {
            continue;
        }
        let whole = src[clo..chi].trim() == content.trim();
        let mut push = |op: &'static str, a: usize, b: usize, rep: String| {
            if on(op) {
                out.push(Mutant {
                    group: group.to_string(),
                    op,
                    lo: a,
                    hi: b,
                    line,
                    orig: src[a..b].to_string(),
                    rep,
                });
            }
        };
        if whole && CONDITIONS.contains(&tag.as_str()) {
            push("SNEG", clo, chi, format!("!({})", &src[clo..chi]));
            if &src[clo..chi] != "true" {
                push("SDEL", clo, chi, "true".into());
            }
        }
        for (a, b, rep, op) in spec_tokens(&src[clo..chi]) {
            push(op, clo + a, clo + b, rep);
        }
    }
}

/// Token mutations of a spec's text: `(lo, hi, replacement, operator)`.
fn spec_tokens(t: &str) -> Vec<(usize, usize, String, &'static str)> {
    let b = t.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    while i < b.len() {
        let rest = &t[i..];
        let c = b[i];
        if ident(c) && !c.is_ascii_digit() {
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() {
            let s = i;
            while i < b.len() && (ident(b[i]) || b[i] == b'.') {
                i += 1;
            }
            let lit = &t[s..i];
            if lit.bytes().all(|d| d.is_ascii_digit())
                && let Ok(n) = lit.parse::<u64>()
                && n < 1_000_000
            {
                out.push((s, i, (n + 1).to_string(), "SCRP"));
                if n > 0 {
                    out.push((s, i, (n - 1).to_string(), "SCRP"));
                }
            }
            continue;
        }
        let ops: [(&str, &str, &'static str); 11] = [
            ("<==>", "", ""),
            ("==>", "&&", "SLCR"),
            ("<=", "<", "SROR"),
            (">=", ">", "SROR"),
            ("==", "!=", "SROR"),
            ("!=", "==", "SROR"),
            ("&&", "||", "SLCR"),
            ("||", "&&", "SLCR"),
            ("<", "<=", "SROR"),
            (">", ">=", "SROR"),
            ("+", "-", "SAOR"),
        ];
        if let Some((tok, rep, op)) = ops.iter().find(|(tok, ..)| rest.starts_with(tok)) {
            if !op.is_empty() {
                out.push((i, i + tok.len(), rep.to_string(), op));
            }
            i += tok.len();
            continue;
        }
        // binary minus only: after a value
        if c == b'-' && !rest.starts_with("--") {
            let prev = t[..i].trim_end().bytes().last();
            if prev.is_some_and(|p| ident(p) || p == b')' || p == b']') {
                out.push((i, i + 1, "+".into(), "SAOR"));
            }
        }
        // One character, which may be several bytes: `i` stays on a character boundary.
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// A group's mutants, by operator.
type Group = (String, Vec<(&'static str, Vec<Mutant>)>);

/// At most `--per-fn` mutants per group, round-robin over its operators, each operator's sites in a
/// seeded order; then `--sample` of those, drawn at random.
fn draw(o: &Opts, all: Vec<Mutant>) -> Vec<Mutant> {
    let mut rng = Rng(o.seed);
    let mut groups: Vec<Group> = vec![];
    for m in all {
        let g = match groups.iter_mut().find(|(g, _)| *g == m.group) {
            Some(g) => g,
            None => {
                groups.push((m.group.clone(), vec![]));
                groups.last_mut().unwrap()
            }
        };
        match g.1.iter_mut().find(|(op, _)| *op == m.op) {
            Some((_, q)) => q.push(m),
            None => g.1.push((m.op, vec![m])),
        }
    }
    let mut plan = vec![];
    for (_, mut queues) in groups {
        for (_, q) in &mut queues {
            rng.shuffle(q);
        }
        let mut n = 0;
        while n < o.per_group && queues.iter().any(|(_, q)| !q.is_empty()) {
            for (_, q) in &mut queues {
                if n < o.per_group
                    && let Some(m) = q.pop()
                {
                    plan.push(m);
                    n += 1;
                }
            }
        }
    }
    if let Some(k) = o.sample {
        rng.shuffle(&mut plan);
        plan.truncate(k);
    }
    plan.sort_by_key(|m| (m.lo, m.hi, m.op, m.rep.clone()));
    plan
}

/// One row of `--json`, and a receipt's record of a false proof.
#[derive(Serialize)]
struct MutantRow<'r> {
    /// The mutant's index in the plan; None for the unmodified file.
    mutant: Option<usize>,
    group: &'r str,
    op: &'r str,
    line: usize,
    orig: &'r str,
    rep: &'r str,
    result: &'r str,
    lost: usize,
    tested: usize,
    witnessed: &'r [Witness],
    false_proofs: &'r [Witness],
    conditional: &'r [Witness],
    note: Option<&'r str>,
}

/// A run's counts, written next to the receipts.
#[derive(Serialize)]
struct Summary<'r> {
    file: String,
    seed: u64,
    runs: usize,
    mutants: usize,
    false_proof: usize,
    conditional: usize,
    refused: usize,
    unwitnessed: usize,
    unchecked: usize,
    untested: usize,
    stillborn: usize,
    crashed: usize,
    original: &'r str,
}

fn report(o: &Opts, src: &str, control: &Outcome, plan: &[Mutant], outcomes: &[Outcome]) -> ! {
    let mut rows = vec![];
    let mut false_proofs = 0;
    let base = o.file.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let receipt = |name: &str, msrc: &str, row: &MutantRow<'_>| {
        if let Some(dir) = &o.receipts {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join(format!("{base}-{name}.sol")), msrc);
            let _ = std::fs::write(
                dir.join(format!("{base}-{name}.json")),
                serde_json::to_string_pretty(row).unwrap_or_default(),
            );
        }
    };
    let show = |o: &Outcome| {
        for w in &o.false_proofs {
            println!(
                "    FALSE PROOF in {}: {} ({}); counterexample: {}",
                w.func, w.what, w.spec, w.cex
            );
        }
        for w in &o.conditional {
            println!(
                "    conditional in {}: {} ({}); counterexample: {}",
                w.func, w.what, w.spec, w.cex
            );
        }
    };
    println!(
        "{:<12} original ({} proved, {} tested)",
        control.result,
        control.verified.len(),
        control.tested
    );
    show(control);
    if control.result == "crashed" {
        eprintln!(
            "error: the verifier crashed on the file: {}",
            control.note.clone().unwrap_or_default()
        );
        std::process::exit(5);
    }
    if control.result == "stillborn" {
        eprintln!("error: the file does not verify: {}", control.note.clone().unwrap_or_default());
        std::process::exit(2);
    }
    if !control.false_proofs.is_empty() {
        false_proofs += 1;
        let row = MutantRow {
            mutant: None,
            group: "",
            op: "",
            line: 0,
            orig: "",
            rep: "",
            result: control.result,
            lost: 0,
            tested: control.tested,
            witnessed: &control.witnessed,
            false_proofs: &control.false_proofs,
            conditional: &control.conditional,
            note: control.note.as_deref(),
        };
        receipt("original", src, &row);
        rows.push(row);
    }
    let orig: FxHashSet<&String> = control.verified.iter().collect();
    for (i, (m, out)) in plan.iter().zip(outcomes).enumerate() {
        let lost = control.verified.iter().filter(|f| !out.verified.contains(f)).count();
        let mut line = format!("{:<12} {}", out.result, m.describe());
        if out.result != "stillborn" && out.result != "crashed" {
            let gained = out.verified.iter().filter(|f| !orig.contains(f)).count();
            let _ = write!(line, " [lost {lost}");
            if gained > 0 {
                let _ = write!(line, ", gained {gained}");
            }
            line.push(']');
        }
        if let Some(n) = &out.note {
            let _ = write!(line, " ({n})");
        }
        println!("{line}");
        show(out);
        let row = MutantRow {
            mutant: Some(i),
            group: &m.group,
            op: m.op,
            line: m.line,
            orig: &m.orig,
            rep: &m.rep,
            result: out.result,
            lost,
            tested: out.tested,
            witnessed: &out.witnessed,
            false_proofs: &out.false_proofs,
            conditional: &out.conditional,
            note: out.note.as_deref(),
        };
        if !out.false_proofs.is_empty() {
            false_proofs += 1;
            receipt(&i.to_string(), &m.apply(src), &row);
        }
        rows.push(row);
    }
    let count = |r: &str| outcomes.iter().filter(|x| x.result == r).count();
    let summary = Summary {
        file: o.file.display().to_string(),
        seed: o.seed,
        runs: o.runs,
        mutants: plan.len(),
        false_proof: count("false-proof"),
        conditional: count("conditional"),
        refused: count("refused"),
        unwitnessed: count("unwitnessed"),
        unchecked: count("unchecked"),
        untested: count("untested"),
        stillborn: count("stillborn"),
        crashed: count("crashed"),
        original: control.result,
    };
    if let Some(dir) = &o.receipts {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(
            dir.join(format!("{base}-summary.json")),
            serde_json::to_string_pretty(&summary).unwrap_or_default(),
        );
    }
    if o.json {
        println!("JSON {}", serde_json::to_string(&rows).expect("rows serialize"));
    }
    println!(
        "soundness results:: {} false proofs, {} conditional, {} refused, {} unwitnessed, {} unchecked, {} untested, {} stillborn, {} crashed; {} mutants",
        count("false-proof"),
        count("conditional"),
        count("refused"),
        count("unwitnessed"),
        count("unchecked"),
        count("untested"),
        count("stillborn"),
        count("crashed"),
        plan.len()
    );
    let _ = find_on_path;
    if false_proofs > 0 {
        std::process::exit(1);
    }
    let crashed = count("crashed");
    if crashed > 0 {
        eprintln!("error: the verifier crashed on {crashed} mutants");
        std::process::exit(5);
    }
    let unchecked = count("unchecked") + usize::from(control.result == "unchecked");
    if unchecked > 0 {
        eprintln!(
            "error: {unchecked} runs gave no oracle result: nothing can be concluded about them"
        );
        std::process::exit(3);
    }
    // Evidence: the oracle ran some proof of the original, and some mutant gave it something to
    // run.
    // Evidence: the original proves something, the oracle exercised every one of its proofs, and
    // enough mutants got a verdict.
    if control.verified.is_empty() {
        eprintln!("error: no oracle evidence: the original proves nothing");
        std::process::exit(4);
    }
    if !control.unexercised.is_empty() {
        eprintln!(
            "error: no oracle evidence for {} of the original's proofs: {}",
            control.unexercised.len(),
            control.unexercised.join(", ")
        );
        std::process::exit(4);
    }
    // A verdict is what the oracle established: a witness, or every proof of the mutant
    // exercised without one. A mutant that proves nothing, or that the oracle skipped or could not
    // fully test, has none.
    let verdict = |x: &&Outcome| {
        matches!(x.result, "false-proof" | "conditional" | "refused" | "unwitnessed")
    };
    let verdicts = outcomes.iter().filter(verdict).count();
    if verdicts < o.min_mutants {
        eprintln!(
            "error: no oracle evidence: {verdicts} of {} mutants got a verdict, {} needed",
            plan.len(),
            o.min_mutants
        );
        std::process::exit(4);
    }
    std::process::exit(0)
}

/// A file `--instrument` rewrote: the source, and the inserted texts' spans in the rewritten
/// text, ascending.
struct Layout {
    src: String,
    inst: String,
    /// `(start, end)` of each inserted text in `inst`, and where in `src` it was inserted.
    spans: Vec<(usize, usize, usize)>,
}

impl Layout {
    /// The layout of `inst`, `src` rewritten by `--instrument`, from the insertions it recorded
    /// beside it; none when they do not decode, do not fit `src`, or rebuild another text.
    #[allow(clippy::disallowed_methods)] // The files are this run's own scratch output.
    fn read(src: &str, inst: &Path) -> Option<Self> {
        let json = std::fs::read_to_string(crate::insertions_path(inst)).ok()?;
        let written = std::fs::read_to_string(inst).ok()?;
        let ins: Vec<crate::speccheck::MapOnly<crate::Insertion>> =
            serde_json::from_str(&json).ok()?;
        let ins: Vec<crate::Insertion> = ins.into_iter().map(|i| i.0).collect();
        let layout = Self::new(src, &ins)?;
        (layout.inst == written).then_some(layout)
    }

    /// `src` with `ins` applied in their order, as `--instrument` applies them: each at its byte
    /// of `src`, from the end, so one applied later at the same byte stands before.
    fn new(src: &str, ins: &[crate::Insertion]) -> Option<Self> {
        // applied from the end: the offsets do not ascend
        if ins.windows(2).any(|w| w[0].at < w[1].at) {
            return None;
        }
        if ins.iter().any(|i| i.at > src.len() || !src.is_char_boundary(i.at)) {
            return None;
        }
        // in text order: ascending offsets, and at one offset the one applied last first
        let mut inst = String::new();
        let mut spans = vec![];
        let mut prev = 0;
        for i in ins.iter().rev() {
            inst.push_str(&src[prev..i.at]);
            let start = inst.len();
            inst.push_str(&i.text);
            spans.push((start, inst.len(), i.at));
            prev = i.at;
        }
        inst.push_str(&src[prev..]);
        Some(Self { src: src.to_string(), inst, spans })
    }

    /// `decl` (`file:line:col` in the rewritten text) as it stands in the source when `file` is
    /// `name`; one inside an inserted text has none and is marked as instrumented.
    fn to_source(&self, decl: &str, name: &str) -> String {
        let mut it = decl.rsplitn(3, ':');
        let (Some(col), Some(line), Some(file)) = (it.next(), it.next(), it.next()) else {
            return decl.to_string();
        };
        let (Ok(line), Ok(col)) = (line.parse::<usize>(), col.parse::<usize>()) else {
            return decl.to_string();
        };
        if file != name {
            return decl.to_string();
        }
        let Some(p) = char_offset(&self.inst, line, col) else {
            return format!("instrumented {decl}");
        };
        // the source offset: `p` less every inserted text before it
        let mut shift = 0;
        for &(start, end, _) in &self.spans {
            if p < start {
                break;
            }
            if p < end {
                return format!("instrumented {decl}");
            }
            shift += end - start;
        }
        let (l, c) = line_col(&self.src, p - shift);
        format!("{name}:{l}:{c}")
    }
}

/// The byte offset of the 1-based `line` and character column `col` in `t`, as `decl_key`
/// counts them; none past the line's end.
fn char_offset(t: &str, line: usize, col: usize) -> Option<usize> {
    let start =
        if line <= 1 { 0 } else { t.match_indices('\n').nth(line - 2).map(|(i, _)| i + 1)? };
    let text = &t[start..];
    let text = &text[..text.find('\n').unwrap_or(text.len())];
    let skip = col.checked_sub(1)?;
    if skip == text.chars().count() {
        return Some(start + text.len());
    }
    text.char_indices().nth(skip).map(|(i, _)| start + i)
}

/// The 1-based line and character column of byte offset `p` in `t`.
fn line_col(t: &str, p: usize) -> (usize, usize) {
    let before = &t[..p];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[start..].chars().count() + 1)
}

/// Whether `--instrument` left anything at `inst` or its insertions. Only a path that is not
/// there at all is unwritten: a dangling link, or one whose metadata cannot be read, is written.
fn wrote_any(inst: &Path) -> bool {
    let absent = |p: &Path| {
        std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    !(absent(inst) && absent(&crate::insertions_path(inst)))
}

/// Whether `--instrument` refused the file's specs: an ordinary error exit, its refusal as a
/// diagnostic of its own, and, as `wrote_any` read it, neither the file nor its insertions
/// written.
fn refused(r: &Output, wrote: bool) -> bool {
    let want = format!("error: {}", crate::INSTRUMENT_REFUSED);
    r.status.code() == Some(1)
        && String::from_utf8_lossy(&r.stderr).lines().any(|l| l == want)
        && !wrote
}

/// Why `--instrument` failed, as a note: a crash, or its exit status and first error. `wrote`
/// is what `wrote_any` read.
fn instrument_failure(r: &Output, wrote: bool) -> String {
    let err = String::from_utf8_lossy(&r.stderr);
    let first = err.lines().find(|l| l.starts_with("error")).unwrap_or("no error reported");
    match r.status.code() {
        None => "`--instrument` was killed by a signal".into(),
        Some(101) => err
            .lines()
            .find(|l| l.contains("panicked"))
            .map_or_else(|| "`--instrument` panicked".into(), str::to_string),
        Some(1) if refused(r, wrote) => crate::INSTRUMENT_REFUSED.into(),
        Some(c) => format!("`--instrument` exited with status {c}: {first}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(t: &str) -> Vec<String> {
        spec_tokens(t)
            .into_iter()
            .map(|(a, b, rep, op)| format!("{op} {}{rep}{}", &t[..a], &t[b..]))
            .collect()
    }

    #[test]
    fn spec_token_mutants() {
        assert_eq!(
            apply("a <= b + 1 ==> c != d"),
            [
                "SROR a < b + 1 ==> c != d",
                "SAOR a <= b - 1 ==> c != d",
                "SCRP a <= b + 2 ==> c != d",
                "SCRP a <= b + 0 ==> c != d",
                "SLCR a <= b + 1 && c != d",
                "SROR a <= b + 1 ==> c == d",
            ]
        );
        // `<==>`, names with digits, hex, unary minus and `--` are left alone
        assert_eq!(apply("x2 <==> 0x10 == -y"), ["SROR x2 <==> 0x10 != -y"]);
        assert_eq!(apply("a - b"), ["SAOR a + b"]);
    }

    #[test]
    fn spec_tokens_step_over_multibyte_characters() {
        // `é` and `≥` are two and three bytes: the tokens around them are still mutated
        assert_eq!(
            apply("x == 1 // é"),
            ["SROR x != 1 // é", "SCRP x == 2 // é", "SCRP x == 0 // é"]
        );
        assert_eq!(apply("é ≥ a < b"), ["SROR é ≥ a <= b"]);
    }

    fn edit(lo: usize, hi: usize, rep: &str) -> Mutant {
        Mutant {
            group: "C".into(),
            op: "SHB",
            lo,
            hi,
            line: 1,
            orig: String::new(),
            rep: rep.into(),
        }
    }

    #[test]
    fn mutant_declarations_read_back_in_the_original() {
        let src = "a\nbc é d\nfn\n";
        let at = |p: usize| {
            let (l, c) = line_col(src, p);
            format!("f.sol:{l}:{c}")
        };
        let fn_at = src.find("fn").unwrap();
        let d_at = src.find('d').unwrap();
        assert_eq!(at(fn_at), "f.sol:3:1");
        assert_eq!(at(d_at), "f.sol:2:6");
        // two lines inserted before the second line: later declarations move down two lines
        let ins = edit(2, 2, "x\ny\n");
        assert_eq!(ins.orig_decl("f.sol:5:1", "f.sol", src), "f.sol:3:1");
        assert_eq!(ins.orig_decl("f.sol:4:6", "f.sol", src), "f.sol:2:6");
        // before the edit, other files and malformed keys are as they were
        assert_eq!(ins.orig_decl("f.sol:1:1", "f.sol", src), "f.sol:1:1");
        assert_eq!(ins.orig_decl("g.sol:5:1", "f.sol", src), "g.sol:5:1");
        assert_eq!(ins.orig_decl("f.sol", "f.sol", src), "f.sol");
        // what the edit wrote has no original
        assert_eq!(ins.orig_decl("f.sol:2:1", "f.sol", src), "mutant f.sol:2:1");
        assert_eq!(ins.orig_decl("f.sol:9:1", "f.sol", src), "mutant f.sol:9:1");
        // a deletion of a line moves what follows up; a longer replacement moves its line's
        // later columns, counted in characters
        let del = edit(2, d_at + 2, "");
        assert_eq!(del.orig_decl("f.sol:2:1", "f.sol", src), "f.sol:3:1");
        let wide = edit(2, 3, "bbb");
        assert_eq!(wide.orig_decl("f.sol:2:8", "f.sol", src), "f.sol:2:6");
    }

    fn ins(at: usize, text: &str) -> crate::Insertion {
        crate::Insertion { at, text: text.into() }
    }

    #[test]
    fn instrumented_declarations_read_back_in_the_source() {
        let src = "a { b } é c\nd\n";
        let (b1, c_at) = (src.find('{').unwrap() + 1, src.find('c').unwrap());
        // as `--instrument` applies them: descending, and two at one byte in push order
        let l = Layout::new(src, &[ins(c_at, "X "), ins(b1, " R1;"), ins(b1, " R2;")]).unwrap();
        assert_eq!(l.inst, "a { R2; R1; b } é X c\nd\n");
        // `c` stood at column 11 and now at 21; `d`'s line is untouched
        assert_eq!(l.to_source("f.sol:1:21", "f.sol"), "f.sol:1:11");
        assert_eq!(l.to_source("f.sol:2:1", "f.sol"), "f.sol:2:1");
        assert_eq!(l.to_source("f.sol:1:1", "f.sol"), "f.sol:1:1");
        // inside an inserted text, past the text, another file, a malformed key
        assert_eq!(l.to_source("f.sol:1:5", "f.sol"), "instrumented f.sol:1:5");
        assert_eq!(l.to_source("f.sol:9:1", "f.sol"), "instrumented f.sol:9:1");
        assert_eq!(l.to_source("g.sol:1:21", "f.sol"), "g.sol:1:21");
        assert_eq!(l.to_source("f.sol", "f.sol"), "f.sol");
    }

    #[test]
    fn insertions_that_do_not_fit_are_refused() {
        let src = "a é b";
        let e = src.find('é').unwrap();
        // ascending, past the end, inside a character
        assert!(Layout::new(src, &[ins(0, "x"), ins(2, "y")]).is_none());
        assert!(Layout::new(src, &[ins(src.len() + 1, "x")]).is_none());
        assert!(Layout::new(src, &[ins(e + 1, "x")]).is_none());
        // a recorded layout that rebuilds another text than the one written is refused
        let dir = std::env::temp_dir().join(format!("solar-verify-layout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inst = dir.join("m.instrumented.sol");
        let json = r#"[{"at":1,"text":" R;"}]"#;
        std::fs::write(crate::insertions_path(&inst), json).unwrap();
        std::fs::write(&inst, "a R; é b").unwrap();
        assert!(Layout::read(src, &inst).is_some());
        std::fs::write(&inst, "a R;  é b").unwrap();
        assert!(Layout::read(src, &inst).is_none());
        // and so are insertions that do not decode as a list of objects
        std::fs::write(&inst, "a R; é b").unwrap();
        std::fs::write(crate::insertions_path(&inst), r#"[[1," R;"]]"#).unwrap();
        assert!(Layout::read(src, &inst).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
