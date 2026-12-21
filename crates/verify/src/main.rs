//! solar-verify: Verus-style deductive verification for Solidity, built on Solar.
mod absint;
mod broadcast;
mod bvlower;
mod ghost;
mod hir;
mod interval;
mod lean;
mod loop_heads;
mod memalias;
mod mutate;
mod operator;
mod prog;
mod refute;
mod sexp;
mod smt;
mod sources;
mod spec;
mod spec_lean;
mod spec_print;
mod speccheck;
mod transcript;
mod ty;
mod tykeys;
mod vc;
mod walk;

use solar_parse::{
    ast,
    interface::{Session, Span, data_structures::map::FxHashSet},
};
use sources::{ImportOpts, Loader};
use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
};

#[cfg(test)]
use snapbox as _;

struct Cli {
    files: Vec<PathBuf>,
    strict: bool,
    timeout: u64,
    dump_smt: Option<PathBuf>,
    dump_lean: Option<PathBuf>,
    lean_namespace: Option<String>,
    emit_lean: Option<PathBuf>,
    only: Option<String>,
    json: bool,
    jobs: usize,
    instrument: Option<PathBuf>,
    dry_run: bool,
    imports: ImportOpts,
    /// `--mutant-of ORIGINAL`, internal to mutation testing: each file holds a mutant of
    /// `ORIGINAL`, verified as if it stood at `ORIGINAL`, so its imports resolve from there.
    mutant_of: Option<PathBuf>,
    /// `--source-digest HEX`, internal to `--jobs`: the digest of the sources the parent
    /// checked (see `sources_digest`). The worker refuses to verify other bytes, and prints the
    /// digest of what it loaded on a `SOURCES` line.
    source_digest: Option<String>,
    spec_check: bool,
    /// `--spec-check-all`: test the proved functions too (see `speccheck`).
    spec_check_all: bool,
    spec_check_runs: usize,
    seed: u64,
    /// `--no-infer`: use hand-written loop invariants only.
    no_infer: bool,
    /// `--show-inferred`: report what inference concluded about each loop.
    show_inferred: bool,
    emit_lean_spec: Option<PathBuf>,
    /// `--emit-spec-json FILE`: write the specs as a `spec_export` document (see `spec_lean`).
    emit_spec_json: Option<PathBuf>,
    lean_spec_module: Option<String>,
    lean_spec_compiler: String,
    lean_spec_bytecode_sha256: String,
    /// `--infer-absint`: also take abstract interpretation's facts as inference candidates.
    infer_absint: bool,
    /// `--infer-bound-measures`: when no distance a loop's guard bounds decreases, also try the
    /// bound alone as the measure.
    infer_bound_measures: bool,
    /// `--emit-loop-heads FILE`: write the loop-head manifest (see `loop_heads`).
    emit_loop_heads: Option<PathBuf>,
    /// `--check-loop-heads FILE`: build the manifest and reject FILE if it differs.
    check_loop_heads: Option<PathBuf>,
    /// `--emit-loop-heads-doc FILE`: write the loop heads as a `loop_heads` document.
    emit_loop_heads_doc: Option<PathBuf>,
}

impl Cli {
    /// The files to verify, as the paths they stand at and, for a mutant, the file holding it.
    fn inputs(&self) -> impl Iterator<Item = (&Path, Option<&Path>)> {
        self.files.iter().map(|file| match &self.mutant_of {
            Some(original) => (original.as_path(), Some(file.as_path())),
            None => (file.as_path(), None),
        })
    }

    /// Whether the run writes or checks a file of its own (a dump, a Lean or spec export, an
    /// instrumented source, the loop heads). Only the sequential run does: `--jobs` children are
    /// given none of these flags, so a run with one of them ignores `--jobs`.
    fn writes_files(&self) -> bool {
        let Self {
            dump_smt,
            dump_lean,
            emit_lean,
            instrument,
            emit_lean_spec,
            emit_spec_json,
            emit_loop_heads,
            check_loop_heads,
            emit_loop_heads_doc,
            ..
        } = self;
        [
            dump_smt,
            dump_lean,
            emit_lean,
            instrument,
            emit_lean_spec,
            emit_spec_json,
            emit_loop_heads,
            check_loop_heads,
            emit_loop_heads_doc,
        ]
        .iter()
        .any(|f| f.is_some())
    }

    /// A loader for the files, or an exit with the reason it cannot be made.
    fn loader<'s, 'a>(&self, sess: &'s Session, arena: &'a ast::Arena) -> Loader<'s, 'a> {
        Loader::new(sess, arena, &self.imports).unwrap_or_else(|error| {
            eprintln!("error: {error}");
            std::process::exit(2)
        })
    }
}

fn parse_cli() -> Cli {
    let mut c = Cli {
        files: vec![],
        strict: false,
        timeout: 10_000,
        dump_smt: None,
        dump_lean: None,
        lean_namespace: None,
        emit_lean: None,
        only: None,
        json: false,
        instrument: None,
        jobs: 1,
        dry_run: false,
        imports: ImportOpts::default(),
        mutant_of: None,
        source_digest: None,
        spec_check: false,
        spec_check_all: false,
        spec_check_runs: 256,
        seed: 0,
        no_infer: false,
        show_inferred: false,
        emit_lean_spec: None,
        emit_spec_json: None,
        lean_spec_module: None,
        lean_spec_compiler: String::new(),
        lean_spec_bytecode_sha256: String::new(),
        infer_absint: false,
        infer_bound_measures: false,
        emit_loop_heads: None,
        check_loop_heads: None,
        emit_loop_heads_doc: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if c.imports.parse_arg(&a, &mut it) {
            continue;
        }
        match a.as_str() {
            "--strict" => c.strict = true,
            "--no-infer" => c.no_infer = true,
            "--show-inferred" => c.show_inferred = true,
            "--infer-absint" => c.infer_absint = true,
            "--infer-bound-measures" => c.infer_bound_measures = true,
            "--timeout" => c.timeout = it.next().and_then(|x| x.parse().ok()).unwrap_or(10_000),
            "--dump-smt" => c.dump_smt = it.next().map(PathBuf::from),
            "--dump-lean" => c.dump_lean = it.next().map(PathBuf::from),
            "--lean-namespace" => c.lean_namespace = it.next(),
            "--emit-lean" => c.emit_lean = it.next().map(PathBuf::from),
            "--only" => c.only = it.next(),
            "--json" => c.json = true,
            "--dry-run" => c.dry_run = true,
            "--spec-check" => c.spec_check = true,
            "--spec-check-all" => {
                c.spec_check = true;
                c.spec_check_all = true;
            }
            "--spec-check-runs" => {
                c.spec_check_runs = it.next().and_then(|x| x.parse().ok()).unwrap_or(256)
            }
            "--seed" => c.seed = it.next().and_then(|x| x.parse().ok()).unwrap_or(0),
            "--instrument" => c.instrument = it.next().map(PathBuf::from),
            "--emit-lean-spec" => c.emit_lean_spec = it.next().map(PathBuf::from),
            "--emit-spec-json" => c.emit_spec_json = it.next().map(PathBuf::from),
            "--emit-loop-heads-doc" => c.emit_loop_heads_doc = it.next().map(PathBuf::from),
            "--emit-loop-heads" => c.emit_loop_heads = it.next().map(PathBuf::from),
            "--check-loop-heads" => c.check_loop_heads = it.next().map(PathBuf::from),
            "--lean-spec-module" => c.lean_spec_module = it.next(),
            "--lean-spec-compiler" => c.lean_spec_compiler = it.next().unwrap_or_default(),
            "--lean-spec-bytecode-sha256" => {
                c.lean_spec_bytecode_sha256 = it.next().unwrap_or_default()
            }
            "--jobs" | "-j" => c.jobs = it.next().and_then(|x| x.parse().ok()).unwrap_or(1),
            "--mutant-of" => c.mutant_of = it.next().map(PathBuf::from),
            "--source-digest" => c.source_digest = it.next(),
            "-h" | "--help" => {
                println!(
                    "usage: solar-verify [--strict] [--timeout MS] [--only Contract.fn] [--jobs N] [--dump-smt FILE] [--instrument OUT.sol] [IMPORT OPTIONS] FILE.sol...\n\n\
                     --dry-run  generate every obligation without running a solver (see --dump-smt)\n\
                     --dump-lean FILE  write the SMT-LIB sent to the solver as a Lean module for\n\
                     \x20          solidity-lean's SolidCore.Verify.VC checks (--lean-namespace NS)\n\
                     --emit-lean DIR  write every query as a Lean term, with DIR/manifest.json\n\
                     \x20          (see crates/verify/LEAN.md)\n\
                     --instrument OUT.sol  write FILE with every @custom:check claim as a require\n\
                     \x20          (deploy that: the verification assumed the checks hold)\n\
                     --emit-lean-spec OUT.lean  write the specs as a Lean module over solidity-lean's SolidCore.Spec\n\
                     \x20          (with --lean-spec-module NAME, --lean-spec-compiler TEXT,\n\
                     \x20          --lean-spec-bytecode-sha256 HEX)\n\
                     --emit-spec-json OUT.json  write the same specs as a spec_export document of the\n\
                     \x20          certification schema (crates/certify-schema); with --emit-lean-spec in\n\
                     \x20          the same run, both describe the same bundle\n\
                     --spec-check  test the trusted contracts (@custom:trusted bodies, interface\n\
                     \x20          specs, the Math.mulDiv summary) against their code in the file\n\
                     --spec-check-all  also test every function the verifier proves against its specs\n\
                     --spec-check-runs N  samples per tested function (default 256); --seed N\n\
                     --emit-loop-heads OUT.json  write what each SSA term at every loop head denotes\n\
                     \x20          (storage slot, parameter, local), bound to the source and compiler\n\
                     --check-loop-heads FILE.json  build that manifest and reject FILE if it differs\n\
                     --emit-loop-heads-doc OUT.json  write the loop heads as a loop_heads document of the\n\
                     \x20          certification schema, with each loop's span and each function's failures\n\
                     --no-infer  use hand-written loop invariants only (no inference)\n\
                     --show-inferred  print the loop invariants and measures inference proved\n\
                     --infer-absint  also take loop facts abstract interpretation finds (octagons,\n\
                     \x20          array segments) as inference candidates, checked like the rest\n\
                     --infer-bound-measures  when no distance a loop's guard bounds decreases, also\n\
                     \x20          try the bound alone as its termination measure (b for a < b)\n\
                     --strict   arithmetic overflow, division by zero, out-of-bounds and pop-on-empty are\n\
                     \x20          verification errors instead of (sound) reverting paths\n\n\
                     Imports resolve as with solar and solc: PREFIX=PATH remappings (CONTEXT:PREFIX=PATH\n\
                     to scope one), --base-path PATH and --include-path PATH (-I). Contracts from imported\n\
                     files are not verified themselves.\n\n\
                     solar-verify mutate --help: spec mutation testing"
                );
                std::process::exit(0);
            }
            _ => c.files.push(PathBuf::from(a)),
        }
    }
    if c.files.is_empty() {
        eprintln!("usage: solar-verify [--strict] FILE.sol...");
        std::process::exit(2);
    }
    if c.infer_absint {
        absint::enable();
    }
    // Each mutant is read as standing at the original's path, so two would share one source:
    // the second would be checked as the first.
    if c.mutant_of.is_some() && c.files.len() != 1 {
        eprintln!("error: `--mutant-of` takes exactly one file");
        std::process::exit(2);
    }
    c
}

/// Which declaration `sp` (a function header) is: its file, line and column. The `--json` rows
/// of verification and of the spec check carry it, so overloads, which share a name, are told
/// apart. `--instrument` inserts its checks within lines, so a header keeps its line, but one
/// after an inserted check on its line moves right: mutation testing reads such keys back through
/// the insertions it records (see `Insertion`).
pub(crate) fn decl_key(sess: &Session, sp: Span) -> String {
    let at = sess.source_map().lookup_char_pos(sp.lo());
    format!("{}:{}:{}", at.file.name.display(), at.data.line, at.data.col.0 + 1)
}

/// The 1-based line of `sp`.
fn line(sess: &Session, sp: Span) -> usize {
    sess.source_map().lookup_char_pos(sp.lo()).data.line
}

fn report(sess: &Session, kind: &str, sp: Span, notes: &[String]) {
    let mut diag = sess.dcx.err(kind.to_string()).span(sp);
    for n in notes {
        diag = diag.note(n.clone());
    }
    diag.emit();
}

/// Reports the ghost code of `program` that is not erasable; returns how many violations there are.
fn report_ghost(sess: &Session, program: &prog::Program<'_>) -> usize {
    for v in &program.ghost_errors {
        let mut notes: Vec<String> = v.func.iter().map(|f| format!("in {f}")).collect();
        notes.push(format!("non-interference: {}", v.rule.note()));
        report(sess, &format!("ghost code is not erasable: {}", v.msg), v.span, &notes);
    }
    program.ghost_errors.len()
}

/// Reports why no proof about the file is attempted (see `prog::Program::refused`).
fn report_refused(sess: &Session, program: &prog::Program<'_>) -> usize {
    for (sp, msg) in &program.refused {
        report(sess, msg, *sp, &[]);
    }
    program.refused.len()
}

/// The verdict mark, coloured when stdout is a terminal.
fn mark(ok: bool) -> &'static str {
    match (ok, std::io::stdout().is_terminal()) {
        (true, true) => "\x1b[32m✔\x1b[0m",
        (true, false) => "✔",
        (false, true) => "\x1b[31m✘\x1b[0m",
        (false, false) => "✘",
    }
}

/// Whether locals are keyed by the compiler's names (see `hir`): `SOLAR_VERIFY_NO_HIR` turns it
/// off, keying every local by its name.
fn hir_enabled() -> bool {
    std::env::var_os("SOLAR_VERIFY_NO_HIR").is_none()
}

/// A session whose diagnostics go to stderr. None are deduplicated (two failures may read alike)
/// or tracked (they are verification results, not compiler bugs).
fn session() -> Session {
    let s = Session::builder().with_stderr_emitter().build();
    s.dcx.set_flags(|f| {
        f.deduplicate_diagnostics = false;
        f.track_diagnostics = false;
    });
    s
}

/// --jobs N: verify each function in its own child process, N at a time. Children re-parse the
/// file (Solar is fast) and run one `--only Contract.fn` each; the parent merges their output.
/// The digest of a file and everything it imports, as loaded: each file's name and bytes, in
/// load order, and each import directive's binding. A `--jobs` worker must verify exactly these
/// bytes.
fn sources_digest(
    files: &[std::sync::Arc<solar_parse::interface::source_map::SourceFile>],
    graph: &[(usize, usize, usize)],
) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for f in files {
        // The name as the source map keys it, not its display, which depends on the session's
        // roots and so differs between a parent that loaded several files and a worker.
        let name = format!("{:?}", f.name);
        h.update((name.len() as u64).to_le_bytes());
        h.update(name.as_bytes());
        h.update((f.src.len() as u64).to_le_bytes());
        h.update(f.src.as_bytes());
    }
    // And how every import directive binds: the same files with other bindings are another
    // program.
    h.update((graph.len() as u64).to_le_bytes());
    for (from, item, to) in graph {
        for n in [from, item, to] {
            h.update((*n as u64).to_le_bytes());
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The counts of a results line, which must read exactly as a verification run writes it:
/// `verification results:: N verified, M errors`, with plain decimal numbers.
fn parse_results(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("verification results:: ")?;
    let (ok, rest) = rest.split_once(" verified, ")?;
    let err = rest.strip_suffix(" errors")?;
    let num = |s: &str| -> Option<usize> {
        let n: usize = s.parse().ok()?;
        (n.to_string() == s).then_some(n)
    };
    let (ok, err) = (num(ok)?, num(err)?);
    (line == format!("verification results:: {ok} verified, {err} errors")).then_some((ok, err))
}

/// What one `--jobs` worker verifies and must report.
struct Worker {
    /// The file the worker is given.
    file: PathBuf,
    /// The digest of the sources the parent checked (see `sources_digest`).
    digest: String,
    /// The path it stands at, as its rows name it.
    path: String,
    /// `Contract.name`.
    name: String,
    /// The declarations it must report, one row each.
    decls: Vec<String>,
    /// The file's specs have errors: its rows are unsupported.
    spec_errors: bool,
}

fn run_parallel(cli: &Cli) -> ! {
    // One worker per function name of each file, with the rows it must report: one per
    // declaration of that name that verification reports on (every one, unsupported, when the
    // file's specs have errors; else those that are not only inlined), at the path it stands at.
    let mut names: Vec<Worker> = vec![];
    let mut fe_errors = 0;
    let sess = session();
    let ok = sess.enter_sequential(|| -> Result<(), ()> {
        let arena = ast::Arena::new();
        let loader = cli.loader(&sess, &arena);
        for (file, (path, mutant)) in cli.files.iter().zip(cli.inputs()) {
            let loaded = loader.load(path, mutant)?;
            let digest = sources_digest(&loaded.files, &loaded.imports);
            let hnames = hir_enabled()
                .then(|| hir::read(&sess, &loaded.files, &loaded.imports, &cli.imports))
                .flatten();
            let program = prog::build(&sess, &arena, &loaded.units, hnames.as_ref());
            for (sp, msg) in &program.errors {
                report(&sess, msg, *sp, &[]);
                fe_errors += 1;
            }
            if !program.refused.is_empty() {
                fe_errors += report_refused(&sess, &program);
                continue;
            }
            if !program.ghost_errors.is_empty() {
                // Not erasable: nothing about this file is verified.
                fe_errors += report_ghost(&sess, &program);
                continue;
            }
            let spec_errors = !program.errors.is_empty();
            let opts = vc::Opts {
                strict: cli.strict,
                infer: !cli.no_infer,
                bound_measures: cli.infer_bound_measures,
            };
            for c in program.contracts.iter().filter(|c| !c.kind.is_interface() && !c.imported) {
                let v = vc::Vc::new(&program, c, smt::Smt::dry(false), &opts);
                for f in &c.funcs {
                    if (f.item.body.is_none() && !f.synthetic) || f.trusted {
                        continue;
                    }
                    if !spec_errors && v.inlined_only(f) {
                        continue;
                    }
                    let n = format!("{}.{}", c.name, f.name);
                    let i = match names.iter().position(|w| w.file == *file && w.name == n) {
                        Some(i) => i,
                        None => {
                            names.push(Worker {
                                file: file.clone(),
                                digest: digest.clone(),
                                path: path.display().to_string(),
                                name: n,
                                decls: vec![],
                                spec_errors,
                            });
                            names.len() - 1
                        }
                    };
                    let w = &mut names[i];
                    w.decls.push(decl_key(&sess, f.item.header.span));
                }
            }
        }
        Ok(())
    });
    if ok.is_err() {
        std::process::exit(2);
    }
    // A name whose declarations are all only inlined is verified in its callers: no worker.
    names.retain(|w| !w.decls.is_empty());
    let exe = std::env::current_exe().expect("current exe");
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outs: Vec<std::sync::Mutex<Option<std::io::Result<std::process::Output>>>> =
        names.iter().map(|_| std::sync::Mutex::new(None)).collect();
    // The binary each worker runs: this one, unless a test swaps in another to show that a
    // worker's broken report is refused.
    let exe = std::env::var_os("SOLAR_VERIFY_WORKER").map_or(exe, PathBuf::from);
    std::thread::scope(|sc| {
        for _ in 0..cli.jobs.max(1) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(Worker { file, name: n, digest, .. }) = names.get(i) else { break };
                    let mut cmd = std::process::Command::new(&exe);
                    cmd.env("SOLAR_VERIFY_CHILD", "1").args([
                        "--timeout",
                        &cli.timeout.to_string(),
                        "--only",
                        n,
                    ]);
                    if cli.strict {
                        cmd.arg("--strict");
                    }
                    if cli.no_infer {
                        cmd.arg("--no-infer");
                    }
                    if cli.show_inferred {
                        cmd.arg("--show-inferred");
                    }
                    if cli.infer_absint {
                        cmd.arg("--infer-absint");
                    }
                    if cli.infer_bound_measures {
                        cmd.arg("--infer-bound-measures");
                    }
                    if cli.dry_run {
                        cmd.arg("--dry-run");
                    }
                    // Always --json: the rows are checked against the counts and the expected
                    // declarations, and merged only when asked for.
                    cmd.arg("--json").arg("--source-digest").arg(digest);
                    cmd.args(cli.imports.args());
                    if let Some(original) = &cli.mutant_of {
                        cmd.arg("--mutant-of").arg(original);
                    }
                    cmd.arg(file);
                    *outs[i].lock().unwrap() = Some(cmd.output());
                }
            });
        }
    });
    let (mut ok_n, mut err_n) = (0usize, fe_errors);
    let mut rows: Vec<mutate::VerifyRow> = vec![];
    // A worker's exit status, results line and rows must tell one story about exactly the
    // declarations it was given: a worker that crashed, or whose report is missing, doubled,
    // about another source or function, or disagrees with its own counts or status, would
    // otherwise vanish into the merged report.
    let mut broken: Vec<String> = vec![];
    for (w, o) in names.iter().zip(outs) {
        let n = &w.name;
        let o = match o.into_inner().unwrap() {
            Some(Ok(o)) => o,
            Some(Err(e)) => {
                broken.push(format!("{n}: could not run: {e}"));
                continue;
            }
            None => {
                broken.push(format!("{n}: did not run"));
                continue;
            }
        };
        let out = String::from_utf8_lossy(&o.stdout);
        let mut counts: Vec<(usize, usize)> = vec![];
        let mut digests: Vec<String> = vec![];
        for line in out.lines() {
            if line.starts_with("verification results::") {
                match parse_results(line) {
                    Some(c) => counts.push(c),
                    None => broken.push(format!("{n}: unreadable results line {line:?}")),
                }
            } else if let Some(d) = line.strip_prefix("SOURCES ") {
                digests.push(d.to_string());
            } else if !line.starts_with("JSON ") {
                println!("{line}");
            }
        }
        for line in String::from_utf8_lossy(&o.stderr).lines() {
            eprintln!("{line}");
        }
        // The worker verified the parent's bytes, and said so.
        if digests != [w.digest.clone()] {
            broken.push(format!("{n}: sources {digests:?}, but the parent checked {}", w.digest));
        }
        let [(ok, err)] = counts[..] else {
            broken.push(format!("{n}: {} results lines", counts.len()));
            continue;
        };
        let want_code = if err == 0 { 0 } else { 1 };
        if o.status.code() != Some(want_code) {
            broken.push(format!("{n}: exited {:?} with {err} errors", o.status.code()));
        }
        let reports = out.lines().filter(|l| l.starts_with("JSON ")).count();
        let r = match mutate::try_verify_rows(&o.stdout) {
            Ok(r) if reports == 1 => r,
            Ok(_) => {
                broken.push(format!("{n}: {reports} JSON reports"));
                continue;
            }
            Err(e) => {
                broken.push(format!("{n}: {e}"));
                continue;
            }
        };
        if let Some(x) = r.iter().find(|x| x.func != *n || x.file != w.path) {
            broken.push(format!("{n}: a row for {} in {}", x.func, x.file));
        }
        // Each expected declaration exactly once, and nothing else.
        let mut got: Vec<&str> = r.iter().map(|x| x.decl.as_str()).collect();
        let mut want: Vec<&str> = w.decls.iter().map(String::as_str).collect();
        got.sort_unstable();
        want.sort_unstable();
        if got != want {
            broken.push(format!("{n}: rows for {got:?}, but its declarations are {want:?}"));
        }
        let verified = r.iter().filter(|x| x.status == "verified").count();
        if w.spec_errors {
            // The file's specs have errors: every row unsupported, and the worker counts nothing
            // (the parent counted the errors).
            if r.iter().any(|x| x.status != "unsupported") || (ok, err) != (0, 0) {
                broken.push(format!("{n}: rows or counts for a file whose specs have errors"));
            }
        } else if verified != ok || r.len() - verified != err {
            broken.push(format!(
                "{n}: {verified} verified of {} rows, but it reports {ok} verified, {err} errors",
                r.len()
            ));
        }
        ok_n += ok;
        err_n += err;
        rows.extend(r);
    }
    if !broken.is_empty() {
        eprintln!(
            "error: {} verification workers gave no usable report: {}",
            broken.len(),
            broken.join("; ")
        );
        std::process::exit(3);
    }
    if cli.json {
        println!("JSON {}", serde_json::to_string(&rows).expect("rows serialize"));
    }
    // Children of functions that are only inlined give no verdict.
    if ok_n == 0 && err_n == 0 {
        err_n += no_function_selected(cli);
    }
    println!("verification results:: {ok_n} verified, {err_n} errors");
    std::process::exit(if err_n == 0 { 0 } else { 1 });
}

/// One function's row of the `--json` output: where it is, what became of it, how long it took, how
/// many obligations it had and what was said about it. Serialized, so every message is valid JSON
/// whatever characters it holds.
#[derive(serde::Serialize)]
struct JsonRow<'r> {
    file: &'r str,
    #[serde(rename = "fn")]
    func: &'r str,
    /// The declaration (see `decl_key`).
    decl: &'r str,
    status: &'r str,
    ms: u128,
    checks: usize,
    msgs: &'r [String],
    /// The function by name and parameter types (see `fn_sig`).
    sig: &'r str,
    /// Each entry of `msgs`, in order, with an id that only its content sets (see
    /// `mutate::Obligation`).
    obligations: &'r [mutate::Obligation],
}

/// `C.f(T1,T2)`: function `f` of contract `c` by its parameter types, as the compiler names
/// them (in name mode, as the verifier types them), so overloads differ and the name holds
/// wherever the function is declared.
fn fn_sig(program: &prog::Program<'_>, c: &prog::Contract<'_>, f: &prog::Func<'_>) -> String {
    let params = match program.names.as_ref().and_then(|n| n.sig(f.span)) {
        Some(s) => s.to_string(),
        None => f.params.iter().map(|(_, t)| t.name()).collect::<Vec<_>>().join(","),
    };
    format!("{}.{}({params})", c.name, f.name)
}

/// A `--json` row as JSON text.
fn json_row(row: &JsonRow<'_>) -> String {
    serde_json::to_string(row).expect("a row is JSON")
}

/// Stack for the verifier's thread: lowering, inlining and term building recurse on the
/// program's nesting, which real libraries (RLP and Merkle trie decoders) make deep.
const STACK_SIZE: usize = 1 << 30;

fn main() {
    let run =
        std::thread::Builder::new().stack_size(STACK_SIZE).spawn(run).expect("spawn verifier");
    // A panic was already reported on stderr; exit as an uncaught one would.
    if run.join().is_err() {
        std::process::exit(101);
    }
}

fn run() {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "mutate") {
        mutate::main(args.skip(1));
    }
    let cli = parse_cli();
    if cli.spec_check {
        spec_check(&cli);
    }
    if cli.jobs > 1 && cli.only.is_none() && !cli.writes_files() {
        run_parallel(&cli);
    }
    let child = std::env::var_os("SOLAR_VERIFY_CHILD").is_some();
    let sess = session();
    let mut total_ok = 0;
    let mut total_err = 0;
    // Functions the run gives a verdict on: eligible, matching `--only` and not only inlined.
    let mut selected = 0usize;
    let mut smt_log = String::new();
    let mut json_rows: Vec<String> = vec![];
    let mut statuses = lean::Statuses::new();
    let want_heads = cli.emit_loop_heads.is_some()
        || cli.check_loop_heads.is_some()
        || cli.emit_loop_heads_doc.is_some();
    if want_heads && cli.files.len() != 1 {
        eprintln!(
            "error: --emit-loop-heads, --emit-loop-heads-doc and --check-loop-heads take one file"
        );
        std::process::exit(2);
    }
    let mut heads: Vec<loop_heads::FnHeads> = vec![];
    let mut heads_manifest: Option<Result<loop_heads::Manifest, String>> = None;
    let mut heads_doc: Option<Result<solar_certify_schema::loops::LoopHeads, String>> = None;
    if let Some(dir) = &cli.emit_lean {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("error: cannot create {}: {e}", dir.display());
            std::process::exit(2);
        }
        lean::start();
    }
    let ok = sess.enter_sequential(|| -> Result<(), ()> {
        let arena = ast::Arena::new();
        let loader = cli.loader(&sess, &arena);
        for (path, mutant) in cli.inputs() {
            let loaded = loader.load(path, mutant)?;
            // A --jobs worker verifies only the bytes its parent checked.
            if let Some(want) = &cli.source_digest {
                let got = sources_digest(&loaded.files, &loaded.imports);
                if *want != got {
                    eprintln!("error: the sources changed since the parent read them: digest {got}, expected {want}");
                    std::process::exit(3);
                }
                println!("SOURCES {got}");
            }
            let names = (cli.instrument.is_none() && hir_enabled())
                .then(|| hir::read(&sess, &loaded.files, &loaded.imports, &cli.imports))
                .flatten();
            if std::env::var_os("SOLAR_VERIFY_HIR_TRACE").is_some() {
                eprintln!("hir: names {}", if names.is_some() { "read" } else { "unavailable" });
            }
            // The Lean export names types by their names.
            let spec_out = cli.emit_lean_spec.is_some() || cli.emit_spec_json.is_some();
            let names = if spec_out { names.map(hir::Names::types_by_name) } else { names };
            let mut program = prog::build(&sess, &arena, &loaded.units, names.as_ref());
            if let Some(mut names) = names {
                names.attach(&program);
                program.names = Some(names);
            }
            if let Some(out) = &cli.instrument {
                instrument(&sess, &program, &loaded.file, out);
                std::process::exit(if program.errors.is_empty() { 0 } else { 1 });
            }
            if spec_out {
                std::process::exit(emit_lean_spec(&sess, &cli, &program, &loaded, path));
            }
            if !child {
                for (sp, msg) in &program.errors {
                    report(&sess, msg, *sp, &[]);
                    total_err += 1;
                }
            }
            // A spec that does not parse, or any other error of the file's specs, leaves what its
            // functions promise unknown: nothing in the file is verified, as for a refused file,
            // and each function's `--json` row says it is unsupported and why, never verified.
            if !program.errors.is_empty() {
                let why: Vec<String> = program
                    .errors
                    .iter()
                    .map(|(sp, m)| format!("{}:{m}", line(&sess, *sp)).replace('\n', " "))
                    .collect();
                for c in program.contracts.iter().filter(|c| !c.kind.is_interface() && !c.imported) {
                    for f in &c.funcs {
                        if (f.item.body.is_none() && !f.synthetic) || f.trusted {
                            continue;
                        }
                        let name = format!("{}.{}", c.name, f.name);
                        if cli.only.as_ref().is_some_and(|o| o != &name && o != &c.name) {
                            continue;
                        }
                        selected += 1;
                        statuses.insert(name.clone(), "unsupported".into());
                        if cli.json {
                            let sig = fn_sig(&program, c, f);
                            let obligations: Vec<mutate::Obligation> = program
                                .errors
                                .iter()
                                .map(|(_, m)| mutate::Obligation::new(&sig, "unsupported", Some(m)))
                                .collect();
                            json_rows.push(json_row(&JsonRow {
                                file: &path.display().to_string(),
                                func: &name,
                                decl: &decl_key(&sess, f.item.header.span),
                                status: "unsupported",
                                ms: 0,
                                checks: 0,
                                msgs: &why,
                                sig: &sig,
                                obligations: &obligations,
                            }));
                        }
                    }
                }
                continue;
            }
            if !program.refused.is_empty() {
                total_err += report_refused(&sess, &program);
                continue;
            }
            if !program.ghost_errors.is_empty() {
                // Ghost code that is not erasable: the proof would not be about the deployed
                // program, so nothing in this file is verified.
                total_err += report_ghost(&sess, &program);
                continue;
            }
            let opts = vc::Opts {
                strict: cli.strict,
                infer: !cli.no_infer,
                bound_measures: cli.infer_bound_measures,
            };
            let mut mk = || {
                if cli.dry_run {
                    smt::Smt::dry(false)
                } else {
                    smt::Smt::new(cli.timeout, false).expect("could not start z3 (set SOLAR_VERIFY_Z3)")
                }
            };
            let proved = broadcast::prove_all(&program, &opts, cli.dry_run, &mut mk);
            if opts.infer && !cli.dry_run {
                let mut mk_probe = || smt::Smt::new(cli.timeout, false).expect("could not start z3 (set SOLAR_VERIFY_Z3)");
                for (ci, found) in vc::infer_ctor_fixed(&program, &opts, &proved, &mut mk_probe) {
                    for (text, span) in found {
                        let Some(sp) = prog::parse_inferred(&sess, &arena, &mut program, &text, span) else { continue };
                        if cli.show_inferred && !child {
                            println!("  inferred contract invariant of {}: {text} (the constructor leaves it so, and no entry point writes it)", program.contracts[ci].name);
                        }
                        program.contracts[ci].invariants.push(sp);
                    }
                }
            }
            for c in &program.contracts {
                if c.kind.is_interface() || c.imported {
                    continue;
                }
                for f in &c.funcs {
                    if (f.item.body.is_none() && !f.synthetic) || f.trusted {
                        continue;
                    }
                    let name = format!("{}.{}", c.name, f.name);
                    if cli.only.as_ref().is_some_and(|o| o != &name && o != &c.name) {
                        continue;
                    }
                    let t0 = std::time::Instant::now();
                    lean::set_unit(name.clone());
                    let smt = if cli.dry_run {
                        smt::Smt::dry(cli.dump_smt.is_some() || cli.dump_lean.is_some())
                    } else {
                        smt::Smt::new(cli.timeout, cli.dump_smt.is_some() || cli.dump_lean.is_some()).expect("could not start z3 (set SOLAR_VERIFY_Z3)")
                    };
                    let mut v = vc::Vc::new(&program, c, smt, &opts);
                    v.proved = proved.clone();
                    if v.inlined_only(f) {
                        continue;
                    }
                    selected += 1;
                    let mut rep = v.verify_fn(f);
                    if c.lock.is_some() && f.is_entry() && !f.is_static() && f.name != "constructor" && rep.unsupported.is_none() {
                        let lr = v.verify_lock(f);
                        rep.checks += lr.checks;
                        rep.fails.extend(lr.fails);
                        if lr.unsupported.is_some() {
                            rep.unsupported = lr.unsupported;
                        }
                    }
                    if let Some(l) = v.smt.log.take() {
                        smt_log.push_str(&l);
                    }
                    // Dropping the solver keeps its recording for --emit-lean.
                    drop(v);
                    let status = if rep.unsupported.is_some() {
                        "unsupported"
                    } else if rep.fails.is_empty() {
                        "verified"
                    } else if rep.fails.iter().all(|f| f.note.is_some()) {
                        "unknown"
                    } else {
                        "failed"
                    };
                    if want_heads {
                        let mut failures = vec![];
                        if let Some((sp, m)) = &rep.unsupported {
                            failures.push(format!("{}: unsupported: {m}", line(&sess, *sp)));
                        }
                        for fl in &rep.fails {
                            let sp = fl.spec.as_ref().map(|s| s.1).unwrap_or(fl.span);
                            let spec = fl.spec.as_ref().map(|s| format!(": {}", s.0)).unwrap_or_default();
                            let note = fl.note.as_ref().map(|n| format!(" ({n})")).unwrap_or_default();
                            failures.push(format!("{}: {}{spec}{note}", line(&sess, sp), fl.kind));
                        }
                        heads.push(loop_heads::FnHeads {
                            name: name.clone(),
                            contract: c.name.clone(),
                            status: status.into(),
                            heads: std::mem::take(&mut rep.loop_heads),
                            failures,
                        });
                    }
                    statuses.insert(name, status.into());
                    if cli.json {
                        let sig = fn_sig(&program, c, f);
                        let mut msgs: Vec<String> = vec![];
                        let mut obligations = vec![];
                        if let Some((sp, m)) = &rep.unsupported {
                            msgs.push(format!("{}:{}", line(&sess, *sp), m));
                            obligations.push(mutate::Obligation::new(&sig, "unsupported", Some(m)));
                        }
                        for fl in &rep.fails {
                            let sp = fl.spec.as_ref().map(|s| s.1).unwrap_or(fl.span);
                            let n = fl.note.clone().map(|n| format!(" ({n})")).unwrap_or_default();
                            msgs.push(format!("{}:{}{}{}", line(&sess, sp), fl.kind, fl.spec.as_ref().map(|s| format!(": {}", s.0)).unwrap_or_default(), n));
                            obligations.push(mutate::Obligation::new(
                                &sig,
                                &fl.kind,
                                fl.spec.as_ref().map(|s| s.0.as_str()),
                            ));
                        }
                        let msgs: Vec<String> = msgs.iter().map(|m| m.replace('\n', " ")).collect();
                        json_rows.push(json_row(&JsonRow {
                            file: &path.display().to_string(),
                            func: &rep.name,
                            decl: &decl_key(&sess, f.item.header.span),
                            status,
                            ms: t0.elapsed().as_millis(),
                            checks: rep.checks,
                            msgs: &msgs,
                            sig: &sig,
                            obligations: &obligations,
                        }));
                    }
                    if let Some((sp, msg)) = &rep.unsupported {
                        report(&sess, &format!("unsupported: {msg}"), *sp, &[format!("in {}", rep.name)]);
                        total_err += 1;
                        continue;
                    }
                    if cli.show_inferred {
                        for l in &rep.inferred {
                            let at = line(&sess, l.span);
                            for (t, origin) in &l.invariants {
                                println!("  inferred {} loop at line {at}: invariant {t} ({origin})", rep.name);
                            }
                            match &l.measure {
                                Some(m) => println!("  inferred {} loop at line {at}: terminates, measure {m}", rep.name),
                                None => println!("  inferred {} loop at line {at}: no termination measure found", rep.name),
                            }
                            println!("  inferred {} loop at line {at}: {} of {} candidates kept", rep.name, l.invariants.len(), l.candidates);
                        }
                    }
                    for (w, span) in &rep.warnings {
                        let mut d = match w.strip_prefix("note: ") {
                            Some(n) => sess.dcx.note(format!("{}: {n}", rep.name)),
                            None => sess.dcx.warn(format!("{}: {w}", rep.name)),
                        };
                        if let Some(span) = span {
                            d = d.span(*span);
                        }
                        d.emit();
                    }
                    if rep.fails.is_empty() {
                        total_ok += 1;
                        println!("{} {} ({} obligations)", mark(true), rep.name, rep.checks);
                    } else {
                        total_err += 1;
                        println!("{} {} ({} of {} obligations failed)", mark(false), rep.name, rep.fails.len(), rep.checks);
                        for fl in &rep.fails {
                            let mut notes = vec![format!("in {}", rep.name)];
                            let mut sp = fl.span;
                            if let Some((text, ssp)) = &fl.spec {
                                notes.push(format!("failing spec: {text}"));
                                if ssp != &fl.span {
                                    let (l, l2) = (line(&sess, *ssp), line(&sess, fl.span));
                                    if l != l2 {
                                        notes.push(format!("spec declared at line {l}; checked at line {l2}"));
                                    }
                                }
                                if fl.kind.starts_with("precondition") || fl.kind.contains("external call") || fl.kind.contains("invariant not preserved") {
                                    sp = fl.span;
                                } else {
                                    sp = *ssp;
                                }
                            }
                            if !fl.cex.is_empty() {
                                let cex: Vec<String> = fl.cex.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                                notes.push(format!("counterexample (pre-state): {}", cex.join(", ")));
                            }
                            if let Some(n) = &fl.note {
                                notes.push(n.clone());
                            }
                            report(&sess, &fl.kind, sp, &notes);
                        }
                    }
                }
            }
            if want_heads {
                // A file that imports others is bound with the closure it was read from, as the
                // spec export binds one, and its slots are the compiler's for the whole closure.
                let path = path.display().to_string();
                let sources = closure_of(Path::new(&path), &loaded, &cli.imports).map(|closure| loop_heads::Sources {
                    path: &path,
                    entry: &loaded.file,
                    files: &loaded.files,
                    remappings: &cli.imports.remappings,
                    closure,
                });
                heads_manifest = Some(sources.as_ref().map_err(Clone::clone).and_then(|sources| {
                    let options = loop_heads::ManifestOptions {
                        dry_run: cli.dry_run,
                        infer: !cli.no_infer,
                        infer_absint: cli.infer_absint,
                        infer_bound_measures: cli.infer_bound_measures,
                        only: cli.only.clone(),
                        strict: cli.strict,
                    };
                    loop_heads::manifest(&sess, sources, options, &heads)
                }));
                if cli.emit_loop_heads_doc.is_some() {
                    heads_doc = Some(sources.as_ref().map_err(Clone::clone).and_then(|sources| {
                        let options = solar_certify_schema::loops::HeadOptions {
                            strict: cli.strict,
                            infer: !cli.no_infer,
                            infer_absint: cli.infer_absint,
                            infer_bound_measures: cli.infer_bound_measures,
                            only: cli.only.clone(),
                            dry_run: cli.dry_run,
                        };
                        loop_heads::document(&sess, sources, options, &heads)
                    }));
                }
            }
        }
        Ok(())
    });
    if want_heads {
        let built = match heads_manifest {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                eprintln!("error: loop-head manifest: {e}");
                std::process::exit(2);
            }
            None => {
                eprintln!("error: loop-head manifest: the file was not verified");
                std::process::exit(2);
            }
        };
        if let Some(out) = &cli.emit_loop_heads {
            let text = serde_json::to_string_pretty(&built).expect("manifest JSON") + "\n";
            if let Err(e) = std::fs::write(out, text) {
                eprintln!("error: cannot write {}: {e}", out.display());
                std::process::exit(2);
            }
        }
        if let Some(out) = &cli.emit_loop_heads_doc {
            use solar_certify_schema::Body;
            let doc = match heads_doc {
                Some(Ok(d)) => d,
                Some(Err(e)) => {
                    eprintln!("error: loop-heads document: {e}");
                    std::process::exit(2);
                }
                None => {
                    eprintln!("error: loop-heads document: the file was not verified");
                    std::process::exit(2);
                }
            };
            let text = match doc.try_write() {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("error: loop-heads document: {e}");
                    std::process::exit(2);
                }
            };
            if let Err(e) = std::fs::write(out, text) {
                eprintln!("error: cannot write {}: {e}", out.display());
                std::process::exit(2);
            }
        }
        if let Some(given) = &cli.check_loop_heads {
            // The manifest is JSON, not a source the session loads.
            #[allow(clippy::disallowed_methods)]
            let given: loop_heads::Manifest = match std::fs::read_to_string(given)
                .map_err(|e| e.to_string())
                .and_then(|t| loop_heads::read_manifest(&t))
            {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("error: --check-loop-heads {}: {e}", given.display());
                    std::process::exit(2);
                }
            };
            // The manifest alone decides: a verification failure shows as a function's status.
            match loop_heads::check(&given, &built) {
                None => {
                    println!("loop-head manifest matches");
                    std::process::exit(0);
                }
                Some(why) => {
                    eprintln!("error: stale loop-head manifest: {why}");
                    std::process::exit(1);
                }
            }
        }
    }
    if let Some(p) = &cli.dump_smt {
        let _ = std::fs::write(p, &smt_log);
    }
    if let Some(p) = &cli.dump_lean {
        let ns = cli.lean_namespace.as_deref().unwrap_or("SolidCore.Verify.VC.Export");
        match transcript::module(&smt_log, ns) {
            Ok(m) => {
                if let Err(e) = std::fs::write(p, m) {
                    eprintln!("error: could not write {}: {e}", p.display());
                    std::process::exit(2);
                }
            }
            Err(e) => {
                eprintln!("error: --dump-lean: {e}");
                std::process::exit(2);
            }
        }
    }
    if let Some(dir) = &cli.emit_lean {
        let run = lean::Run {
            arguments: std::env::args().skip(1).collect(),
            options: lean::LeanOptions {
                dry_run: cli.dry_run,
                only: cli.only.clone(),
                strict: cli.strict,
                timeout_ms: cli.timeout,
            },
            statuses: &statuses,
            solvers: lean::solver_versions(cli.dry_run),
        };
        let errors = sess.enter_sequential(|| lean::write(&sess, dir, run));
        for e in &errors {
            eprintln!("error: --emit-lean: {e}");
        }
        total_err += errors.len();
    }
    if cli.json {
        println!(
            "JSON {}",
            if json_rows.is_empty() {
                "[]".to_string()
            } else {
                format!("[{}]", json_rows.join(","))
            }
        );
    }
    if ok.is_err() {
        std::process::exit(2);
    }
    // A run that selects nothing proves nothing: it must not pass.
    if selected == 0 && total_err == 0 && !child {
        total_err += no_function_selected(&cli);
    }
    println!("verification results:: {total_ok} verified, {total_err} errors");
    std::process::exit(if total_err == 0 { 0 } else { 1 });
}

/// Reports that no function was selected for verification and returns the error count.
fn no_function_selected(cli: &Cli) -> usize {
    match &cli.only {
        Some(o) => eprintln!(
            "error: no function was verified: `--only {o}` selected no function to verify"
        ),
        None => eprintln!("error: no function was verified: the input has no function to verify"),
    }
    1
}

/// --spec-check: test the trusted contracts of each file against their code (see `speccheck`).
fn spec_check(cli: &Cli) -> ! {
    let sess = session();
    let o = speccheck::Opts {
        runs: cli.spec_check_runs,
        seed: cli.seed,
        timeout: cli.timeout,
        only: cli.only.clone(),
        all: cli.spec_check_all,
        strict: cli.strict,
    };
    let mut t = speccheck::Totals::default();
    // Files that had no target: another file's targets must not stand in for them.
    let mut empty: Vec<String> = vec![];
    let ok = sess.enter_sequential(|| -> Result<(), ()> {
        let arena = ast::Arena::new();
        let loader = cli.loader(&sess, &arena);
        // Every file is read and its program built, the very program the samples run against,
        // before any is sampled. The session is fresh, so any error it holds then (in a source,
        // a spec, or one the lexer or parser recovered past) fails the run before a single
        // verdict is printed.
        let mut built = vec![];
        for (file, (path, mutant)) in cli.files.iter().zip(cli.inputs()) {
            let loaded = loader.load(path, mutant)?;
            let program = if cli.spec_check_all {
                proof_program(&sess, &arena, cli, &loaded)
            } else {
                prog::build(&sess, &arena, &loaded.units, None)
            };
            for (sp, msg) in &program.errors {
                report(&sess, msg, *sp, &[]);
            }
            built.push((file, loaded, program));
        }
        let errors = sess.dcx.err_count();
        if errors > 0 {
            eprintln!("error: {errors} errors in the files' sources or specs: what they specify is not checked");
            std::process::exit(2);
        }
        for (file, loaded, program) in &built {
            let unit = *loaded.units.last().expect("the file to verify is loaded");
            let r = speccheck::run(&sess, unit, program, file, &loaded.file.src, loaded.files.len() > 1, &o);
            if r.held + r.violated + r.untested == 0 {
                empty.push(file.display().to_string());
            }
            t.held += r.held;
            t.violated += r.violated;
            t.untested += r.untested;
            t.rows.extend(r.rows);
        }
        Ok(())
    });
    if ok.is_err() {
        std::process::exit(2);
    }
    if cli.json {
        println!("JSON {}", serde_json::to_string(&t.rows).expect("rows serialize"));
    }
    println!(
        "spec-check results:: {} held, {} violated, {} not tested",
        t.held, t.violated, t.untested
    );
    if t.violated > 0 {
        std::process::exit(1);
    }
    if !empty.is_empty() {
        eprintln!(
            "error: the spec check exercised nothing in {}: no target to test",
            empty.join(", ")
        );
        std::process::exit(4);
    }
    // Every target needs a verdict from samples it was exercised on: a check with no target, or
    // with one untested or one whose requires no sample satisfied, did not test what it names.
    if t.rows.is_empty() {
        eprintln!("error: the spec check exercised nothing: no target to test");
        std::process::exit(4);
    }
    let idle: Vec<&str> =
        t.rows.iter().filter(|r| !r.exercised()).map(|r| r.label.as_str()).collect();
    if !idle.is_empty() {
        let all = if idle.len() == t.rows.len() { " (it exercised nothing)" } else { "" };
        eprintln!(
            "error: no sample exercised {} of {} targets{all}: {}",
            idle.len(),
            t.rows.len(),
            idle.join(", ")
        );
        std::process::exit(4);
    }
    std::process::exit(0);
}

/// The program as verification builds it: names resolved by the compiler, and the contract
/// invariants inference adds, which every proof assumes on entry. `--spec-check-all` tests
/// the proved functions against this program, so a sample assumes exactly what the proof does.
fn proof_program<'a>(
    sess: &Session,
    arena: &'a ast::Arena,
    cli: &Cli,
    loaded: &sources::Loaded<'a>,
) -> prog::Program<'a> {
    let names = hir_enabled()
        .then(|| hir::read(sess, &loaded.files, &loaded.imports, &cli.imports))
        .flatten();
    let mut program = prog::build(sess, arena, &loaded.units, names.as_ref());
    if let Some(mut names) = names {
        names.attach(&program);
        program.names = Some(names);
    }
    if cli.no_infer || !program.refused.is_empty() || !program.ghost_errors.is_empty() {
        return program;
    }
    let opts =
        vc::Opts { strict: cli.strict, infer: true, bound_measures: cli.infer_bound_measures };
    let mut mk =
        || smt::Smt::new(cli.timeout, false).expect("could not start z3 (set SOLAR_VERIFY_Z3)");
    let proved = broadcast::prove_all(&program, &opts, false, &mut mk);
    for (ci, found) in vc::infer_ctor_fixed(&program, &opts, &proved, &mut mk) {
        for (text, span) in found {
            if let Some(sp) = prog::parse_inferred(sess, arena, &mut program, &text, span) {
                program.contracts[ci].invariants.push(sp);
            }
        }
    }
    program
}

/// One text `--instrument` inserted: `text` at byte `at` of the file it rewrote. It writes them,
/// in the order it applied them, to `insertions_path` of its output, as a list of objects.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Insertion {
    pub(crate) at: usize,
    pub(crate) text: String,
}

/// Where `--instrument OUT` writes its insertions: `OUT.insertions.json`.
pub(crate) fn insertions_path(out: &Path) -> PathBuf {
    let mut p = out.as_os_str().to_owned();
    p.push(".insertions.json");
    PathBuf::from(p)
}

/// The diagnostic `--instrument` ends with when the file's specs have errors and it writes
/// nothing: `mutate --soundness` reads it as a refusal, not a failure to run.
pub(crate) const INSTRUMENT_REFUSED: &str =
    "nothing instrumented: the file's specs have errors, so no `@custom:check` is written";

/// Write the file with each \x60@custom:check P\x60 as \x60require(P, "...")\x60: at the start of
/// the function body for a function's checks, before the statement for a statement's. The checks
/// are the runtime half of a checked claim: verification assumed them.
/// Writes `file` with every `@custom:check` as a `require`. The verification assumed the checks
/// hold, so one in an imported file, which this does not rewrite, is an error. A file whose specs
/// have errors is not written either, nor its insertions: a refused check would be left out, or
/// written as a `require` the proof does not assume, and an earlier output is left as it was.
fn instrument(
    sess: &Session,
    program: &prog::Program<'_>,
    file: &std::sync::Arc<solar_parse::interface::source_map::SourceFile>,
    out: &Path,
) {
    if !program.errors.is_empty() {
        for (sp, msg) in &program.errors {
            report(sess, msg, *sp, &[]);
        }
        sess.dcx.err(INSTRUMENT_REFUSED).emit();
        return;
    }
    let in_file =
        |sp: Span| std::sync::Arc::ptr_eq(&sess.source_map().lookup_byte_offset(sp.lo()).sf, file);
    let mut imported_checks = vec![];
    let src = file.src.to_string();
    let off = |sp: Span| sess.source_map().lookup_byte_offset(sp.lo()).pos.0 as usize;
    let off_hi = |sp: Span| sess.source_map().lookup_byte_offset(sp.hi()).pos.0 as usize;
    let req = |text: &str| {
        let msg = text.replace(['"', '\\'], "'");
        format!("require({text}, \"solar-verify check failed: {msg}\");")
    };
    // (offset, text to insert), applied from the end
    let mut ins: Vec<(usize, String)> = vec![];
    let mut seen = FxHashSet::default();
    for c in &program.contracts {
        for f in &c.funcs {
            let Some(b) = &f.item.body else { continue };
            if f.checks.is_empty() || !seen.insert(b.span.lo()) {
                continue;
            }
            if !in_file(b.span) {
                imported_checks.push(b.span);
                continue;
            }
            let lb = off(b.span);
            let at = src[lb..].find('{').map(|i| lb + i + 1).unwrap_or(lb);
            let body: String = f.checks.iter().map(|ck| format!(" {}", req(&ck.text))).collect();
            ins.push((at, body));
        }
    }
    for (sp, specs) in &program.stmt_specs {
        let checks: Vec<String> =
            specs.iter().filter(|(t, _)| t == "check").map(|(_, s)| req(&s.text)).collect();
        if checks.is_empty() {
            continue;
        }
        if !in_file(*sp) {
            imported_checks.push(*sp);
            continue;
        }
        let (lo, hi) = (off(*sp), off_hi(*sp));
        // a declaration keeps its scope; any other statement is wrapped in a block, so the check
        // stays with it even as the single statement of an if or loop
        let decl = program.decl_stmts.contains(sp);
        if decl {
            ins.push((lo, format!("{} ", checks.join(" "))));
        } else {
            ins.push((lo, format!("{{ {} ", checks.join(" "))));
            ins.push((hi, " }".into()));
        }
    }
    if !imported_checks.is_empty() {
        for sp in imported_checks {
            sess.dcx
                .err("cannot instrument a `@custom:check` in an imported file")
                .span(sp)
                .note("the verification assumed it holds; instrument that file, or flatten it in")
                .emit();
        }
        std::process::exit(1);
    }
    ins.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut o = src;
    for (at, t) in &ins {
        o.insert_str(*at, t);
    }
    std::fs::write(out, o).expect("write instrumented source");
    let ins: Vec<Insertion> = ins.into_iter().map(|(at, text)| Insertion { at, text }).collect();
    let json = serde_json::to_string(&ins).expect("insertions serialize");
    std::fs::write(insertions_path(out), json).expect("write the instrumented source's insertions");
    eprintln!(
        "wrote {} ({} checks as require)",
        out.display(),
        program.stmt_specs.values().flatten().filter(|(t, _)| t == "check").count()
            + program
                .contracts
                .iter()
                .flat_map(|c| c.funcs.iter())
                .map(|f| f.checks.len())
                .sum::<usize>()
    );
}

/// Write the specs of `file` as a Lean module (`--emit-lean-spec`) and as a `spec_export`
/// document (`--emit-spec-json`), see `spec_lean.rs`. The module is rendered from the document
/// as read back from its JSON, so the two say the same thing. Nothing is written when the file has
/// front-end errors, ghost code that is not erasable, or a spec the export does not translate.
/// A file that imports others is exported with the closure it was read from (`closure_of`).
fn emit_lean_spec(
    sess: &Session,
    cli: &Cli,
    program: &prog::Program<'_>,
    loaded: &sources::Loaded<'_>,
    file: &Path,
) -> i32 {
    use sha2::Digest;
    use solar_certify_schema::{Body, spec::SpecExport};
    let source = &*loaded.file;
    let mut errors = 0;
    for (sp, msg) in &program.errors {
        report(sess, msg, *sp, &[]);
        errors += 1;
    }
    errors += report_ghost(sess, program) + report_refused(sess, program);
    if errors > 0 {
        return 1;
    }
    // The module opens and closes its namespace by name: one Lean does not read as a name, such
    // as a default from a file name with a combining accent, is refused before anything is written.
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let module = match &cli.lean_spec_module {
        Some(module) => module.clone(),
        None => format!("SolidCore.Spec.Export.{stem}"),
    };
    if cli.emit_lean_spec.is_some() && !spec_print::is_namespace(&module) {
        let why = match &cli.lean_spec_module {
            Some(_) => format!(
                "--lean-spec-module `{module}` is not a Lean namespace: give at least two \
                 dot-separated ASCII identifiers ([A-Za-z_][A-Za-z0-9_]*)"
            ),
            None => format!(
                "the file name `{stem}` does not make the default namespace `{module}` a Lean \
                 namespace (at least two dot-separated ASCII identifiers, \
                 [A-Za-z_][A-Za-z0-9_]*): give one with --lean-spec-module"
            ),
        };
        sess.dcx.err(format!("cannot export to Lean: {why}")).emit();
        return 1;
    }
    // The manifest binds the file; a file that imports others is bound with every file it was read
    // from, as the stage manifest binds its compile, so a spec that reaches into them is bound too.
    let closure = match closure_of(file, loaded, &cli.imports) {
        Ok(closure) => closure,
        Err(why) => {
            sess.dcx.err(format!("cannot export to Lean: {why}")).emit();
            return 1;
        }
    };
    let Some(&unit) = loaded.units.last() else {
        sess.dcx.err("cannot export to Lean: no file was loaded").emit();
        return 1;
    };
    let digest: String =
        sha2::Sha256::digest(source.src.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let mut options = vec![];
    if cli.strict {
        options.push("--strict".to_string());
    }
    let opts = spec_lean::Opts {
        module,
        source: file.display().to_string(),
        source_sha256: digest,
        compiler: cli.lean_spec_compiler.clone(),
        options,
        bytecode_sha256: cli.lean_spec_bytecode_sha256.clone(),
    };
    match spec_lean::export(program, unit, &opts) {
        Ok(mut export) => {
            export.doc.closure = closure;
            let json = match export.doc.try_write() {
                Ok(json) => json,
                Err(e) => {
                    sess.dcx.err(format!("the spec export is not written: {e}")).emit();
                    return 1;
                }
            };
            let doc = match SpecExport::read(&json) {
                Ok(doc) => doc,
                Err(e) => {
                    sess.dcx.err(format!("the spec export does not read back: {e}")).emit();
                    return 1;
                }
            };
            let mut outs = vec![];
            if let Some(out) = &cli.emit_spec_json {
                outs.push((out, json));
            }
            if let Some(out) = &cli.emit_lean_spec {
                outs.push((out, spec_print::module(&doc, &opts.module, &export.lean_only)));
            }
            for (out, text) in outs {
                if let Err(e) = std::fs::write(out, text) {
                    sess.dcx.err(format!("cannot write {}: {e}", out.display())).emit();
                    return 1;
                }
            }
            0
        }
        Err((sp, msg)) => {
            report(sess, &format!("cannot export to Lean: {msg}"), sp, &[]);
            1
        }
    }
}

/// The closure a file was read from, as the stage manifest binds a compile's: every loaded file by
/// the path solar names it with and the SHA-256 of its bytes, the import remappings in order, and
/// `manifest::closure_sha256` of both. `None` for a file that imports none; an error for a
/// closure that cannot be bound (a remapping that does not parse, a path loaded twice) or that
/// does not replay: whose files and remappings alone do not bind every import as the run did
/// (`sources::replay`), as when an import was found through an include path.
fn closure_of(
    given: &Path,
    loaded: &sources::Loaded<'_>,
    imports: &sources::ImportOpts,
) -> Result<Option<solar_certify_schema::spec::SpecClosure>, String> {
    use sha2::Digest;
    use solar_certify_schema::{
        Sha256,
        manifest::{Remapping, SourceFile, closure_sha256},
        spec::SpecClosure,
    };
    let files = &loaded.files;
    if files.len() <= 1 {
        return Ok(None);
    }
    // The outputs name the file by the path it was given by; in a closure that must be the path
    // the closure lists it under, or the outputs would name a file the closure does not hold.
    let entry = files.last().map(|f| f.name.display().to_string());
    let given = given.display().to_string();
    if entry.as_deref() != Some(given.as_str()) {
        return Err(format!(
            "the file was given as {given}, but its closure names it {}: give it by that path",
            entry.unwrap_or_default()
        ));
    }
    let sources: Vec<SourceFile> = files
        .iter()
        .map(|f| SourceFile {
            path: f.name.display().to_string(),
            sha256: Sha256(sha2::Sha256::digest(f.src.as_bytes()).into()),
        })
        .collect();
    let parsed = imports.parsed_remappings()?;
    // A closure is replayed from the files it lists and its remappings: a remapping to an absolute
    // path names no file it lists.
    let absolute = sources::absolute_remappings(&imports.remappings);
    if !absolute.is_empty() {
        return Err(sources::absolute_remappings_why(&absolute));
    }
    let remappings: Vec<Remapping> = parsed
        .iter()
        .map(|r| Remapping {
            context: r.context.clone(),
            prefix: r.prefix.clone(),
            path: r.path.clone(),
        })
        .collect();
    let source_closure_sha256 = closure_sha256(&sources, &remappings)?;
    let closure = SpecClosure { sources, remappings, source_closure_sha256 };
    closure.validate().map_err(|why| format!("the closure does not hold: {}", why.join("; ")))?;
    // Bound only by what it records: an import some other input bound would replay otherwise.
    let names: Vec<String> = closure.sources.iter().map(|s| s.path.clone()).collect();
    sources::replay(loaded, &names, &parsed, imports)?;
    Ok(Some(closure))
}
