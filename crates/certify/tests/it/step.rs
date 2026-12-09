//! The step wrapper on signals: a TERM, INT or HUP to `solar-certify step` kills the command it
//! runs and ends the wrapper with that signal, as `tools/certify/admit.sh`'s replay traps did,
//! rather than leaving the command running.

use solar_certify::lake::{IsoLean, LakeLean, LakeSettings, Lean};
use std::{
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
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

/// Writes an executable script.
fn script(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A build's Lean process runs in a sandbox of its own (`lean_iso.sh`'s): a stand-in lean that
/// remounts the home and the build directory writable and writes into both leaves only its
/// output, which the build directory receives. Run as the toolchain's own lean, as builds ran
/// before, it writes into the build directory.
#[test]
fn a_build_s_lean_writes_only_its_outputs() {
    if let Err(e) = solar_certify::sandbox::check_userns() {
        eprintln!("skipped: {e}");
        return;
    }
    // Outside /tmp, which the sandboxes replace.
    let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let project = home.join("lean");
    let build = project.join(".lake/build");
    std::fs::create_dir_all(&build).unwrap();
    let tc = home.join("toolchain");
    // The toolchain's lake compiles the module with the lean beside it.
    script(
        &tc.join("bin/lake"),
        "#!/bin/sh\nmkdir -p .lake/build/lib/lean\nexec \"$(dirname \"$0\")/lean\" X.lean -o \"$PWD/.lake/build/lib/lean/X.olean\"\n",
    );
    script(
        &tc.join("bin/lean"),
        "#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=$2; shift; done
mount -o remount,bind,rw \"$HOME\" 2>/dev/null; mount -o remount,bind,rw \"$HOME/lean/.lake/build\" 2>/dev/null
unshare -r -m sh -c 'mount -o remount,bind,rw \"$HOME\"; echo pwned > \"$HOME/marker\"' 2>/dev/null
echo pwned > \"$HOME/marker\" 2>/dev/null; echo pwned > \"$HOME/lean/.lake/build/marker\" 2>/dev/null
echo olean > \"$out\"\n",
    );
    script(&tc.join("bin/leanchecker"), "#!/bin/sh\n");
    std::fs::create_dir_all(tc.join("lib/lean")).unwrap();
    let step = |lake: &Path| {
        let status = Command::new(super::DRIVER)
            .args(["step", "--rw"])
            .arg(&build)
            .args(["--unit", "build-X", "--"])
            .arg(lake)
            .args(["-KleanMemory=3000", "build", "X"])
            .env("HOME", &home)
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(status.success());
    };
    step(&tc.join("bin/lake"));
    assert!(build.join("marker").is_file(), "the stand-in lean writes the build directory");
    assert!(!home.join("marker").exists());
    std::fs::remove_dir_all(&build).unwrap();
    std::fs::create_dir_all(&build).unwrap();

    // The run's build: CERTIFY_WRAP, the step wrapper, then the sysroot's lake.
    let bin = solar_certify::sandbox::sysroot(
        &tc,
        &project.join(".lake/certify-sysroot"),
        Path::new(super::DRIVER),
    )
    .unwrap();
    assert!(
        bin.join("leanchecker").is_symlink()
            && home.join("lean/.lake/certify-sysroot/lib").is_symlink()
    );
    let mut iso = IsoLean::new(bin, &tc, &build);
    iso.env.push(("HOME".into(), home.display().to_string()));
    let mut lean =
        LakeLean::new("lake".into(), project.clone(), LakeSettings::default(), home.join("log"));
    lean.iso = Some(iso);
    lean.build_prefix =
        [super::DRIVER, "step", "--rw", build.to_str().unwrap(), "--unit", "build-X", "--"]
            .map(String::from)
            .to_vec();
    lean.build(&["X".into()]).unwrap();
    assert_eq!(std::fs::read_to_string(build.join("lib/lean/X.olean")).unwrap(), "olean\n");
    assert!(!build.join("marker").exists() && !home.join("marker").exists());
    assert_eq!(std::fs::read_dir(build.join(".iso")).unwrap().count(), 0);
}
