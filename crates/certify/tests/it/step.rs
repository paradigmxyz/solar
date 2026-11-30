//! The step wrapper on signals: a TERM, INT or HUP to `solar-certify step` kills the command it
//! runs and ends the wrapper with that signal, as `tools/certify/admit.sh`'s replay traps did,
//! rather than leaving the command running.

use std::{
    os::unix::process::ExitStatusExt,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

/// Waits up to ten seconds for `done`.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether `pid` is a live process (not gone, not a zombie).
fn alive(pid: i32) -> bool {
    std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        let stat = String::from_utf8_lossy(&stat);
        stat.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

#[test]
fn a_signal_ends_the_step_and_its_command() {
    for (name, sig) in [("TERM", libc::SIGTERM), ("INT", libc::SIGINT), ("HUP", libc::SIGHUP)] {
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("pid");
        let mut step = Command::new(super::DRIVER)
            .args(["step", "--unit", "t", "--", "sh", "-c", "echo $$ > \"$0\"; exec sleep 300"])
            .arg(&pidfile)
            .spawn()
            .unwrap();
        wait_for("the command", || {
            Path::new(&pidfile).is_file() && std::fs::metadata(&pidfile).unwrap().len() > 0
        });
        let pid: i32 =
            String::from_utf8(std::fs::read(&pidfile).unwrap()).unwrap().trim().parse().unwrap();
        assert!(alive(pid), "{name}: the command is not running");
        // SAFETY: signalling the step this test started.
        assert_eq!(unsafe { libc::kill(step.id() as i32, sig) }, 0);
        let status = step.wait().unwrap();
        assert_eq!(status.signal(), Some(sig), "{name}: the step ended with {status}");
        wait_for("the command to end", || !alive(pid));
    }
}
