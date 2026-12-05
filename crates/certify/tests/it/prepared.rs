//! `run --prepare-only` in a scratch checkout whose runs are under `Certified/`, as the pinned
//! checkout's are: what it leaves in the checkout and how it exits.

use super::{Scratch, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::provenance::{CleanTree, clean_tree};
use solar_certify_schema::{Body, request::CertifyRequest};
use std::{
    path::{Path, PathBuf},
    process::Output,
};

impl Scratch {
    /// Runs `run --prepare-only` on `counter.sol` with the escape hatches a scratch checkout
    /// needs, its run in `Certified/counter`.
    fn prepare_certified(&self) -> Output {
        let mut cmd = self.driver();
        cmd.env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only"]);
        cmd.output().unwrap()
    }

    /// Runs `run --prepare-only` as [Self::prepare_certified] does, with `git`, the first on
    /// `PATH`, running `script` before the real git.
    fn prepare_with_git(&self, script: &str) -> Output {
        let path = std::env::var_os("PATH").unwrap();
        let git =
            std::env::split_paths(&path).map(|d| d.join("git")).find(|g| g.is_file()).unwrap();
        let bin = self.tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(
            bin.join("git"),
            format!("#!/bin/sh\n{script}\nexec '{}' \"$@\"\n", git.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut paths = vec![bin];
        paths.extend(std::env::split_paths(&path));
        let mut cmd = self.driver();
        cmd.env("PATH", std::env::join_paths(paths).unwrap())
            .env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only"]);
        cmd.output().unwrap()
    }
}

/// The request a run's `request:` line names, under the checkout `lean`, when it is one the run
/// could hand Lean: it reads, and every document it names is beside it with its digest.
fn usable_request(lean: &Path, stdout: &str) -> Option<PathBuf> {
    let rel = stdout.lines().find_map(|l| l.strip_prefix("request: "))?;
    let path = lean.join(rel);
    let request = CertifyRequest::read(&std::fs::read_to_string(&path).ok()?).ok()?;
    let dir = path.parent()?;
    let documents = request
        .documents
        .iter()
        .all(|d| solar_certify::util::sha256_file(&dir.join(&d.path)).is_ok_and(|h| h == d.sha256));
    let source = std::fs::read(dir.join(&request.source.path))
        .is_ok_and(|b| solar_certify::util::sha256(&b) == request.source.sha256);
    (documents && source && !request.documents.is_empty()).then_some(path)
}

fn names(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names.join(" ")
}

/// What a prepared run writes in `Certified/counter`, its copy of the source and the bytecode pin
/// among them, is the driver's own output, which the checkout's provenance does not count; a file
/// the driver does not write there still counts.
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
    let run = lean.join("Certified/counter");
    assert!(run.join("counter.sol").is_file() && run.join("bytecode.hex").is_file());
    let mut lines = vec![format!("prepared: {:?}", dirty())];
    std::fs::write(run.join("extra.sol"), "contract Extra {}\n").unwrap();
    lines.push(format!("an extra file: {:?}", dirty()));
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
prepared: []
an extra file: ["untracked or ignored: Certified/counter/extra.sol"]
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
    let run = lean.join("Certified/counter");
    let moved = lean.join("Certified/moved");
    let outside = s.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // The first git the driver starts once the source is copied into the run, which reads the
    // checkout's state before solar compiles, moves the run's directory and puts a link to
    // `outside`, holding the same source, in its place.
    let out = s.prepare_with_git(&format!(
        "if [ -f '{run}/counter.sol' ] && [ ! -L '{run}' ]; then\n  /bin/mv '{run}' '{moved}' && /bin/cp '{moved}/counter.sol' '{outside}/' && /bin/ln -s '{outside}' '{run}' || exit 99\nfi",
        run = run.display(),
        moved = moved.display(),
        outside = outside.display(),
    ));
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(run.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()), "{stdout}\n{stderr}");
    let request = usable_request(&lean, &stdout);
    let staged =
        request.as_ref().is_some_and(|r| r.starts_with(lean.join(solar_certify::run::RUNS_DIR)));
    assert_data_eq!(
        format!(
            "outside: {}\nkept in the opened directory: {}\nusable request in the run's own directory: {staged}\nprepared: {}",
            names(&outside),
            names(&moved),
            stdout.lines().any(|l| l.starts_with("PREPARED: "))
        ),
        str![[r#"
outside: counter.sol
kept in the opened directory: bytecode.hex counter.sol options
usable request in the run's own directory: true
prepared: true
"#]]
    );
}

/// A run whose private directory is moved once its request is written, a link to a directory
/// outside the checkout holding another request put in its place, is refused: it never reports a
/// request or `PREPARED` its name no longer holds, and the link's target keeps its file.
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
    let lean = s.tmp.path().join("lean");
    let runs = lean.join(solar_certify::run::RUNS_DIR);
    let outside = s.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("certify_request.json"), "planted").unwrap();
    // The first git the driver starts once the request is written moves the run's private
    // directory and puts a link to `outside` in its place.
    let out = s.prepare_with_git(&format!(
        "for d in '{runs}'/counter.*; do\n  if [ -f \"$d/certify_request.json\" ] && [ ! -L \"$d\" ]; then\n    /bin/mv \"$d\" \"$d.moved\" && /bin/ln -s '{outside}' \"$d\" || exit 99\n  fi\ndone",
        runs = runs.display(),
        outside = outside.display(),
    ));
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let last = stderr.lines().last().unwrap_or("");
    let refused = last.contains("no longer names the directory the run opened");
    assert_data_eq!(
        format!(
            "outside: {} {}\nprepared: {}\nrefused: {refused}\nexit: {:?}",
            names(&outside),
            std::fs::read_to_string(outside.join("certify_request.json")).unwrap(),
            stdout.lines().any(|l| l.starts_with("PREPARED: ")),
            out.status.code(),
        ),
        str![[r#"
outside: certify_request.json planted
prepared: false
refused: true
exit: Some(1)
"#]]
    );
}
