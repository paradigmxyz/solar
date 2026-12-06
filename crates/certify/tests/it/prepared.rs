//! `run --prepare-only` in a scratch checkout whose runs are under `Certified/`, as the pinned
//! checkout's are: what it leaves in the checkout and how it exits.

use super::{Scratch, git, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::provenance::{CleanTree, clean_tree};
use solar_certify_schema::{Body, Kind, manifest::StageManifest, request::CertifyRequest};
use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

impl Scratch {
    /// Runs `run --prepare-only` on `counter.sol` with the escape hatches a scratch checkout
    /// needs, its run in `Certified` under its default name.
    fn prepare_certified(&self) -> Output {
        let mut cmd = self.driver();
        cmd.env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only"]);
        cmd.output().unwrap()
    }

    /// Runs `run --prepare-only` as [Self::prepare_certified] does, named `name`, with the test
    /// running `script` each time a git the driver starts opens the scratch checkout's
    /// configuration, while that git waits: the configuration includes a FIFO, which git opens and
    /// reads to its end only once `script` has run and the test has closed it.
    fn prepare_with_git(&self, name: &str, script: &str) -> Output {
        let lean = self.tmp.path().join("lean");
        let config = lean.join(".git/config");
        let saved = std::fs::read(&config).unwrap();
        let fifo = self.tmp.path().join("config.fifo");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        git(&lean, &["config", "include.path", fifo.to_str().unwrap()]);
        let mut cmd = self.driver();
        cmd.env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only", "--name", name])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = cmd.spawn().unwrap();
        let done = AtomicBool::new(false);
        let out = std::thread::scope(|s| {
            // A writer opens without waiting only while a reader, a git, has the FIFO open.
            let server = s.spawn(|| {
                loop {
                    let open =
                        OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&fifo);
                    match open {
                        Ok(writer) => {
                            let status =
                                Command::new("/bin/sh").arg("-c").arg(script).status().unwrap();
                            assert!(status.success(), "the script failed: {status}");
                            drop(writer);
                        }
                        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => {
                            if done.load(Ordering::SeqCst) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Err(e) => panic!("opening {}: {e}", fifo.display()),
                    }
                }
            });
            let out = child.wait_with_output().unwrap();
            done.store(true, Ordering::SeqCst);
            server.join().unwrap();
            out
        });
        std::fs::write(&config, saved).unwrap();
        std::fs::remove_file(&fifo).unwrap();
        out
    }

    /// Runs `run --prepare-only` named `name` and this process's id, a name no earlier run
    /// had, where the first git the driver starts once the run's request is written runs `action`
    /// on the run's private directory `$d`, once.
    fn act_on_the_request(&self, name: &str, action: &str) -> Output {
        let name = run_name(name);
        self.prepare_with_git(
            &name,
            &format!(
                "for d in '{runs}'/{name}.*; do\n  if [ -f \"$d/certify_request.json\" ] && [ ! -e '{tmp}/acted' ]; then\n    : > '{tmp}/acted' && {action} || exit 99\n  fi\ndone",
                runs = runs().display(),
                tmp = self.tmp.path().display(),
            ),
        )
    }
}

/// The name [Scratch::act_on_the_request] gives a run named `name`.
/// The name of a run of `counter.sol` that names itself, in the driver's run name grammar.
const COUNTER: &str = "counter_0000abcd";

fn run_name(name: &str) -> String {
    format!("{name}_{:08x}", std::process::id())
}

/// Whether any private directory of the run named `name`, or one it was moved to, holds a
/// verdict.
fn has_verdict(name: &str) -> bool {
    let prefix = format!("{}.", run_name(name));
    std::fs::read_dir(runs()).unwrap().any(|e| {
        let e = e.unwrap();
        e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix))
            && e.path().join("verdict.json").symlink_metadata().is_ok()
    })
}

/// Where the driver makes each run's private directory.
fn runs() -> PathBuf {
    solar_certify::cli::workspace_root().join(solar_certify::run::RUNS_DIR)
}

/// The request a run's `request:` line names, when it is one the run could hand Lean: it reads,
/// every document it names, and the source, is beside it with its digest, and the source is the
/// one its stage manifest names.
fn usable_request(stdout: &str) -> Option<PathBuf> {
    let path = PathBuf::from(stdout.lines().find_map(|l| l.strip_prefix("request: "))?);
    let request = CertifyRequest::read(&std::fs::read_to_string(&path).ok()?).ok()?;
    let dir = path.parent()?;
    let documents = request
        .documents
        .iter()
        .all(|d| solar_certify::util::sha256_file(&dir.join(&d.path)).is_ok_and(|h| h == d.sha256));
    let source = std::fs::read(dir.join(&request.source.path))
        .is_ok_and(|b| solar_certify::util::sha256(&b) == request.source.sha256);
    // The staged source is the one the stage manifest was checked against.
    let manifest = request.documents.iter().find(|d| d.kind == Kind::StageManifest)?;
    let manifest =
        StageManifest::read(&std::fs::read_to_string(dir.join(&manifest.path)).ok()?).ok()?;
    let checked = manifest.sources.iter().any(|f| f.sha256 == request.source.sha256);
    (documents && source && checked && !request.documents.is_empty()).then_some(path)
}

fn names(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names.join(" ")
}

/// What a prepared run writes in its directory under `Certified`, its copy of the source and the
/// bytecode pin among them, is the driver's own output, which the checkout's provenance does not
/// count; a file the driver does not write there still counts.
#[test]
fn a_prepared_run_leaves_the_checkout_clean() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let lean = s.tmp.path().join("lean");
    let dirty = || {
        let allow: &dyn Fn(&str) -> bool = &solar_certify::cli::is_driver_output;
        clean_tree(&lean, &CleanTree { allow: Some(allow), ..Default::default() }).unwrap()
    };
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    let name = solar_certify::run::default_name(&s.tmp.path().join("counter.sol")).unwrap();
    let run = lean.join("Certified").join(&name);
    assert!(run.join(format!("{name}.sol")).is_file() && run.join("bytecode.hex").is_file());
    let mut lines = vec![format!("prepared: {:?}", dirty())];
    std::fs::write(run.join("extra.sol"), "contract Extra {}\n").unwrap();
    lines.push(format!("an extra file: {:?}", dirty()));
    assert_data_eq!(
        lines.join("\n").replace(&name, "<name>"),
        str![[r#"
prepared: []
an extra file: ["untracked or ignored: Certified/<name>/extra.sol"]
"#]]
    );
}

/// A prepared run ends with its `PREPARED` line and exits 0: what was asked, the inputs and the
/// request, holds.
#[test]
fn a_prepared_run_exits_zero() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let last = stdout.lines().last().unwrap_or("");
    assert!(last.starts_with("PREPARED: "), "{stdout}\n{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
}

/// A run whose directory is moved once the driver opened it and copied the source there, a link to
/// a directory outside the checkout put in its place, keeps its inputs in the directory it opened
/// and writes its request to its own private directory: the link's target keeps only the copy of
/// the source put there, and the request the run reports is one Lean could use.
#[test]
fn a_run_directory_swapped_for_a_link_keeps_its_writes() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let lean = s.tmp.path().join("lean");
    let run = lean.join(format!("Certified/{COUNTER}"));
    let moved = lean.join("Certified/moved");
    let outside = s.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // The first git the driver starts once the source is copied into the run, which reads the
    // checkout's state before solar compiles, moves the run's directory and puts a link to
    // `outside`, holding the same source, in its place.
    let out = s.prepare_with_git(COUNTER, &format!(
        "if [ -f '{run}/{COUNTER}.sol' ] && [ ! -L '{run}' ]; then\n  /bin/mv '{run}' '{moved}' && /bin/cp '{moved}/{COUNTER}.sol' '{outside}/' && /bin/ln -s '{outside}' '{run}' || exit 99\nfi",
        run = run.display(),
        moved = moved.display(),
        outside = outside.display(),
    ));
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(run.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()), "{stdout}\n{stderr}");
    let request = usable_request(&stdout);
    let staged = request.as_ref().is_some_and(|r| r.starts_with(runs()));
    assert_data_eq!(
        format!(
            "outside: {}\nkept in the opened directory: {}\nusable request in the run's own directory: {staged}\nprepared: {}",
            names(&outside),
            names(&moved),
            stdout.lines().any(|l| l.starts_with("PREPARED: "))
        ),
        str![[r#"
outside: counter_0000abcd.sol
kept in the opened directory: bytecode.hex counter_0000abcd.sol options
usable request in the run's own directory: true
prepared: true
"#]]
    );
}

/// A run whose private directory is moved once its request is written, a link to a directory
/// outside the checkout holding another request put in its place, is refused: it never reports
/// `PREPARED` for a directory its name no longer holds, and the link's target keeps its file.
#[test]
fn a_private_run_directory_swapped_for_a_link_is_refused() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let outside = s.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("certify_request.json"), "planted").unwrap();
    let action =
        format!("/bin/mv \"$d\" \"$d.moved\" && /bin/ln -s '{}' \"$d\"", outside.display());
    let out = s.act_on_the_request("swapped_dir", &action);
    assert_data_eq!(
        format!(
            "outside: {} {}\n{}\nverdict on disk: {}",
            names(&outside),
            std::fs::read_to_string(outside.join("certify_request.json")).unwrap(),
            refusal(&out),
            has_verdict("swapped_dir"),
        ),
        str![[r#"
outside: certify_request.json planted
prepared: false
exit: Some(1)
last: [..]/swapped_dir_[..].[..] no longer names the directory the run opened: it was moved or replaced
verdict on disk: false
"#]]
    );
}

/// A run whose request is replaced once it is written, by another file renamed over it or by a
/// link to a copy of its own bytes, is refused before `PREPARED`: the request is read again
/// through the run's open directory, without following a link, and must have the digest the
/// driver wrote it with.
#[test]
fn a_replaced_request_is_refused() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let renamed = s.act_on_the_request(
        "renamed_over",
        "printf '{}' > \"$d/.other\" && /bin/mv \"$d/.other\" \"$d/certify_request.json\"",
    );
    std::fs::remove_file(s.tmp.path().join("acted")).unwrap();
    let copy = s.tmp.path().join("copy.json");
    let linked = s.act_on_the_request(
        "linked",
        &format!(
            "/bin/cp \"$d/certify_request.json\" '{copy}' && /bin/rm \"$d/certify_request.json\" && /bin/ln -s '{copy}' \"$d/certify_request.json\"",
            copy = copy.display()
        ),
    );
    assert_data_eq!(
        format!(
            "renamed over:\n{}\nlinked:\n{}\nverdict on disk: {}",
            refusal(&renamed),
            refusal(&linked),
            has_verdict("renamed_over") || has_verdict("linked"),
        ),
        str![[r#"
renamed over:
prepared: false
exit: Some(1)
last: [..]/renamed_over_[..].[..]/certify_request.json is not the file the run wrote: its contents changed
linked:
prepared: false
exit: Some(1)
last: [..]/linked_[..].[..]/certify_request.json is not the file the run wrote: it is a symbolic link
verdict on disk: false
"#]]
    );
}

/// A run whose staged source, a document its request names or a stage its stage manifest names
/// is overwritten in place once the request is written is refused before `PREPARED`, and
/// leaves no verdict: each is read again through the run's open directory, by the check each
/// step's loader makes, and must have the digest the request or the stage manifest records.
#[test]
fn a_changed_input_is_refused_before_prepared() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let action = format!("printf '//\\n' >> \"$d/{}.sol\"", run_name("source_changed"));
    let source = s.act_on_the_request("source_changed", &action);
    std::fs::remove_file(s.tmp.path().join("acted")).unwrap();
    let ast = s.act_on_the_request("ast_changed", "printf ' ' >> \"$d/solc_ast.json\"");
    std::fs::remove_file(s.tmp.path().join("acted")).unwrap();
    // A stage the stage manifest names, which no document of the request names itself.
    let stage = s.act_on_the_request(
        "stage_changed",
        "{ f=$(find \"$d\" -name Evm1.json | head -1); [ -n \"$f\" ] && printf ' ' >> \"$f\"; }",
    );
    assert_data_eq!(
        format!(
            "source:\n{}\nsolc AST:\n{}\nstage:\n{}\nverdict on disk: {}",
            refusal(&source),
            refusal(&ast),
            refusal(&stage),
            has_verdict("source_changed")
                || has_verdict("ast_changed")
                || has_verdict("stage_changed"),
        ),
        str![[r#"
source:
prepared: false
exit: Some(1)
last: [..]/source_changed_[..].[..]/source_changed_[..].sol is not the file the run wrote: its contents changed
solc AST:
prepared: false
exit: Some(1)
last: [..]/ast_changed_[..].[..]/solc_ast.json is not the file the run wrote: its contents changed
stage:
prepared: false
exit: Some(1)
last: [..]/stage_changed_[..].[..]/[..]Evm1.json is not the file the run wrote: its contents changed
verdict on disk: false
"#]]
    );
}

/// A checkout with a negative-control table is refused before anything is compiled, prepared or
/// not, and leaves no verdict: the driver credits no negative control yet. With
/// `--no-negatives`, whose caveat keeps a run below `CERTIFIED`, the same checkout prepares.
#[test]
fn a_negatives_table_is_refused() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let lean = PathBuf::from(s.path("lean"));
    let table = lean.join(solar_certify::guard::NEGATIVES_TABLE);
    std::fs::create_dir_all(table.parent().unwrap()).unwrap();
    std::fs::write(&table, "{}\n").unwrap();
    git(&lean, &["add", "-A"]);
    git(&lean, &["commit", "-q", "-m", "negatives table"]);
    let run = |name: &str, flags: &[&str]| {
        let mut cmd = s.driver();
        cmd.env("SOLIDITY_LEAN_DIR", &lean)
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &s.path("counter.sol"), "--name", &run_name(name)])
            .args(flags);
        cmd.output().unwrap()
    };
    let prepared = run("table_prepared", &["--prepare-only"]);
    let full = run("table_run", &[]);
    assert_data_eq!(
        format!(
            "prepared:
{}
run:
{}
verdict on disk: {}",
            refusal(&prepared),
            refusal(&full),
            has_verdict("table_prepared") || has_verdict("table_run"),
        ),
        str![[r#"
prepared:
prepared: false
exit: Some(1)
last: certify: error: the solidity-lean checkout has a negative-control table at Certify/Negative/table.json, and the driver credits no negative control: run with --no-negatives, which keeps the run below CERTIFIED
run:
prepared: false
exit: Some(1)
last: certify: error: the solidity-lean checkout has a negative-control table at Certify/Negative/table.json, and the driver credits no negative control: run with --no-negatives, which keeps the run below CERTIFIED
verdict on disk: false
"#]]
    );
    if !s.can_prepare() {
        return;
    }
    let skipped = run("table_skipped", &["--prepare-only", "--no-negatives"]);
    assert_data_eq!(
        refusal(&skipped),
        str![[r#"
prepared: true
exit: Some(0)
last: certify: warning: solidity-lean at [..], not the pinned [..]
"#]]
    );
}

/// Whether a run printed `PREPARED`, its exit status and the last line of its standard error.
fn refusal(out: &Output) -> String {
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    format!(
        "prepared: {}\nexit: {:?}\nlast: {}",
        stdout.lines().any(|l| l.starts_with("PREPARED: ")),
        out.status.code(),
        stderr.lines().last().unwrap_or(""),
    )
}
