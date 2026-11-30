//! `run --prepare-only` in a scratch checkout whose runs are under `Certified/`, as the pinned
//! checkout's are: what it leaves in the checkout and how it exits.

use super::{DRIVER, Scratch, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::provenance::{CleanTree, clean_tree};
use std::process::{Command, Output};

impl Scratch {
    /// Runs `run --prepare-only` on `counter.sol` with the escape hatches a scratch checkout
    /// needs, at the compiled tier (the certified tier refuses a source without
    /// `@custom:succeeds-if` before the request) and named `counter_0000abcd`, a name of the
    /// driver's form, so that its inputs are in `Certified/counter_0000abcd`.
    fn prepare_certified(&self) -> Output {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("SOLAR", &self.solar)
            .env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only"])
            .args(["--tier", "compiled", "--name", "counter_0000abcd"]);
        cmd.output().unwrap()
    }
}

/// What a prepared run writes in `Certified/NAME`, its copy of the source and the bytecode pin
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
    let lean = s.tmp.path().join("lean");
    let dirty = || {
        let allow: &dyn Fn(&str) -> bool = &solar_certify::cli::is_driver_output;
        clean_tree(&lean, &CleanTree { allow: Some(allow), ..Default::default() }).unwrap()
    };
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    let run = lean.join("Certified/counter_0000abcd");
    assert!(run.join("counter_0000abcd.sol").is_file() && run.join("bytecode.hex").is_file());
    let mut lines = vec![format!("prepared: {:?}", dirty())];
    std::fs::write(run.join("extra.sol"), "contract Extra {}\n").unwrap();
    lines.push(format!("an extra file: {:?}", dirty()));
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
prepared: []
an extra file: ["untracked or ignored: Certified/counter_0000abcd/extra.sol"]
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
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let last = stdout.lines().last().unwrap_or("");
    assert!(last.starts_with("PREPARED: "), "{stdout}\n{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
}
