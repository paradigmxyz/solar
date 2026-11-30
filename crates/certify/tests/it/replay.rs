//! The kernel replay on signals: a TERM, INT or HUP to the driver while the frozen checker's
//! `replay` runs kills the replay and everything in its cgroup, releases the cgroup and ends the
//! driver with that signal, as the step wrapper does, rather than leaving the replay running.
//!
//! The driver here is this test binary, running [`replay_on_a_fixture`] on a cgroup fixture tree
//! with the ending signals blocked from its start, so that only the replay's own wait takes them
//! (the test harness's other threads would otherwise die of the default action).

use solar_certify::{
    lake::{Invocation, ReplayCgroup},
    resources::Roots,
};
use std::{
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const ROOT: &str = "CERTIFY_TEST_REPLAY_ROOT";

/// Whether `pid` is a live process (not gone, not a zombie).
fn alive(pid: i32) -> bool {
    std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        let stat = String::from_utf8_lossy(&stat);
        stat.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

/// Waits up to ten seconds for `done`; false when it timed out.
fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

#[test]
#[ignore = "the driver of a_signal_ends_the_replay_and_its_cgroup"]
fn replay_on_a_fixture() {
    // NOTE: run on its own, as by `--run-ignored all`, it has no fixture and does nothing.
    let Some(root) = std::env::var_os(ROOT).map(PathBuf::from) else { return };
    // A delegated parent that holds the driver, and the replay cgroup as the kernel makes it.
    let cgroup = format!("cgroup/run.slice/certify-{}-replay", std::process::id());
    write(&root.join("proc/self/cgroup"), "0::/run.slice/driver\n");
    write(&root.join("cgroup/run.slice/cgroup.subtree_control"), "memory\n");
    write(&root.join(&cgroup).join("cgroup.procs"), "");
    write(&root.join(&cgroup).join("cgroup.subtree_control"), "");
    let replay = ReplayCgroup {
        roots: Roots { cgroup: root.join("cgroup"), proc: root.join("proc") },
        parent: "/run.slice".into(),
        hold: Vec::new(),
        admission_dir: root.join("admission"),
        result: root.join("replay_admission.json"),
        sandbox: None,
    };
    let inv = Invocation {
        argv: ["sh", "-c", "echo $$ > \"$0\"; exec sleep 300"]
            .into_iter()
            .map(String::from)
            .chain([root.join("pid").display().to_string()])
            .collect(),
        env: Vec::new(),
        dir: root.clone(),
    };
    let ran = replay.run(&inv, &root.join("replay.log"), 1, 100);
    panic!("the replay returned instead of ending the driver: {ran:?}");
}

#[test]
fn a_signal_ends_the_replay_and_its_cgroup() {
    for (name, sig) in [("TERM", libc::SIGTERM), ("INT", libc::SIGINT), ("HUP", libc::SIGHUP)] {
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("pid");
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["replay::replay_on_a_fixture", "--exact", "--ignored", "--nocapture"])
            .env(ROOT, tmp.path());
        // SAFETY: the hook only calls sigemptyset, sigaddset and sigprocmask, which are
        // async-signal-safe, on a set on its own stack.
        unsafe {
            cmd.pre_exec(|| {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                    libc::sigaddset(&mut set, sig);
                }
                libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
                Ok(())
            });
        }
        let mut driver = cmd.spawn().unwrap();
        let started = wait_for(|| std::fs::read(&pidfile).is_ok_and(|p| p.ends_with(b"\n")));
        assert!(started, "{name}: the replay did not start");
        let pid: i32 =
            String::from_utf8(std::fs::read(&pidfile).unwrap()).unwrap().trim().parse().unwrap();
        assert!(alive(pid), "{name}: the replay is not running");
        // SAFETY: signalling the driver this test started.
        assert_eq!(unsafe { libc::kill(driver.id() as i32, sig) }, 0);
        let mut status = None;
        let ended = wait_for(|| {
            status = driver.try_wait().unwrap();
            status.is_some()
        });
        if !ended {
            // SAFETY: killing the processes this test started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            let _ = driver.kill();
            let _ = driver.wait();
            panic!("{name}: the driver did not end on the signal");
        }
        let status = status.unwrap();
        assert_eq!(status.signal(), Some(sig), "{name}: the driver ended with {status}");
        assert!(wait_for(|| !alive(pid)), "{name}: the replay outlived the driver");
        // The whole cgroup was killed; on a fixture its directory stays, since the kernel's
        // files in it are plain files.
        let kill = std::fs::read_dir(tmp.path().join("cgroup/run.slice"))
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().ends_with("-replay"))
            .map(|e| std::fs::read_to_string(e.path().join("cgroup.kill")));
        assert_eq!(kill.map(Result::ok), Some(Some("1".to_string())), "{name}: no cgroup.kill");
    }
}
