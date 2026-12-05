//! `run --prepare-only` in a scratch checkout whose runs are under `Certified/`, as the pinned
//! checkout's are: what it leaves in the checkout and how it exits.

use super::{Scratch, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::provenance::{CleanTree, clean_tree};
use std::process::Output;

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
/// a directory outside the checkout put in its place, writes the rest of the run into the
/// directory it opened: the link's target keeps only the copy of the source put there, and the
/// run is still prepared.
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
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path).map(|d| d.join("git")).find(|g| g.is_file()).unwrap();
    let bin = s.tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("git"),
        format!(
            "#!/bin/sh\nif [ -f '{run}/counter.sol' ] && [ ! -L '{run}' ]; then\n  /bin/mv '{run}' '{moved}' && /bin/cp '{moved}/counter.sol' '{outside}/' && /bin/ln -s '{outside}' '{run}' || exit 99\nfi\nexec '{git}' \"$@\"\n",
            run = run.display(),
            moved = moved.display(),
            outside = outside.display(),
            git = git.display(),
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&path));
    let mut cmd = s.driver();
    cmd.env("PATH", std::env::join_paths(paths).unwrap())
        .env("SOLIDITY_LEAN_DIR", s.path("lean"))
        .env("CERTIFY_ALLOW_UNPINNED", "1")
        .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
        .args(["run", &s.path("counter.sol"), "--prepare-only"]);
    let out = cmd.output().unwrap();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(run.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()), "{stdout}\n{stderr}");
    let names = |dir: &std::path::Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names.join(" ")
    };
    let kept = ["bytecode.hex", "options", "pins.json", "solc_ast.json"]
        .iter()
        .all(|f| moved.join(f).is_file());
    assert_data_eq!(
        format!(
            "outside: {}\nkept in the opened directory: {kept}\nprepared: {}",
            names(&outside),
            stdout.lines().any(|l| l.starts_with("PREPARED: "))
        ),
        str![[r#"
outside: counter.sol
kept in the opened directory: true
prepared: true
"#]]
    );
}
