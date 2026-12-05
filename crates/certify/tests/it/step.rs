//! The step wrapper on signals: a TERM, INT or HUP to `solar-certify step` kills the command it
//! runs and ends the wrapper with that signal, as `tools/certify/admit.sh`'s replay traps did,
//! rather than leaving the command running.

use solar_certify::lake::{IsoLean, LakeLean, LakeSettings, Lean};
use std::{
    os::unix::{
        fs::PermissionsExt,
        process::{CommandExt, ExitStatusExt},
    },
    path::Path,
    process::{Command, Stdio},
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

/// The lake fixture request, written in `run` with every file it names, its source, its documents
/// and the stages of its stage manifest, each with the digest the request or the manifest records;
/// the request's text, which the caller writes.
fn whole_request(run: &Path) -> String {
    use solar_certify_schema::{Body, Kind, manifest::StageManifest, request::CertifyRequest};
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lake");
    let text = std::fs::read_to_string(fixtures.join("request.json")).unwrap();
    let mut req = CertifyRequest::read(&text).unwrap();
    let put = |rel: &Path, text: &str| {
        solar_certify::util::write(&run.join(rel), text).unwrap();
        solar_certify::util::sha256(text.as_bytes())
    };
    req.source.sha256 = put(Path::new(&req.source.path), "contract C {}\n");
    for d in &mut req.documents {
        let text = if d.kind == Kind::StageManifest {
            let schema = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../certify-schema/tests/fixtures/stage_manifest.json");
            let mut m = StageManifest::read(&std::fs::read_to_string(schema).unwrap()).unwrap();
            let dir = Path::new(&d.path).parent().unwrap();
            for s in &mut m.stages {
                s.sha256 = put(&dir.join(&s.file), &format!("{}\n", s.file));
            }
            m.write()
        } else {
            format!("{}\n", d.path)
        };
        d.sha256 = put(Path::new(&d.path), &text);
    }
    req.write()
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

/// A build gets the run's directory from the handle the driver holds, through the step wrapper
/// and the further sandbox of each Lean process: moved while the build runs, a link to another
/// directory put where it was and then put back, the build's Lean process still reads the request
/// and writes beside it in the run's directory, and the link's target gets nothing.
#[test]
fn a_build_gets_the_run_directory_from_its_handle() {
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
    let outside = home.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let tc = home.join("toolchain");
    script(
        &tc.join("bin/lake"),
        "#!/bin/sh\nmkdir -p .lake/build/lib/lean\nexec \"$(dirname \"$0\")/lean\" X.lean -o \"$PWD/.lake/build/lib/lean/X.olean\"\n",
    );
    // A stand-in lean that reads the request at the run's fixed path, says it is ready, waits to
    // be let go, tries to overwrite the request, writes its part's report in the run's writable
    // out/ and waits until the name is back.
    script(
        &tc.join("bin/lean"),
        "#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=$2; shift; done
d=/tmp/certify-run
cat \"$d/request.json\" > /dev/null || exit 3
: > \"$d/out/ready\"
n=0; while [ ! -f \"$d/out/go\" ] && [ $n -lt 2000 ]; do sleep 0.01; n=$((n+1)); done
if (echo overwritten > \"$d/request.json\") 2>/dev/null; then : > \"$d/out/overwrote\"; fi
echo part > \"$d/out/X.report.json\"
: > \"$d/out/done\"
n=0; while [ ! -f \"$d/out/back\" ] && [ $n -lt 2000 ]; do sleep 0.01; n=$((n+1)); done
echo olean > \"$out\"\n",
    );
    script(&tc.join("bin/leanchecker"), "#!/bin/sh\n");
    std::fs::create_dir_all(tc.join("lib/lean")).unwrap();
    let bin = solar_certify::sandbox::sysroot(
        &tc,
        &project.join(".lake/certify-sysroot"),
        Path::new(super::DRIVER),
    )
    .unwrap();
    let mut iso = IsoLean::new(bin, &tc, &build);
    iso.env.push(("HOME".into(), home.display().to_string()));
    let mut lean = LakeLean::new("lake".into(), project, LakeSettings::default(), home.join("log"));
    lean.iso = Some(iso);
    let staging = std::sync::Arc::new(
        solar_certify::util::private_run_dir(&home, Path::new("runs"), "r").unwrap(),
    );
    let request = staging.path().join("request.json");
    let text = whole_request(staging.path());
    solar_certify::util::write(&request, &text).unwrap();
    for d in solar_certify::sandbox::RUN_OUTPUTS {
        staging.mkdir(d).unwrap();
    }
    lean.staging = Some(staging.clone());
    lean.expect(&request, solar_certify::util::sha256(text.as_bytes()));
    lean.current = Some(request);
    let fd = staging.fd().to_string();
    lean.build_prefix = [
        super::DRIVER,
        "step",
        "--rw",
        build.to_str().unwrap(),
        "--run-fd",
        &fd,
        "--unit",
        "build-X",
        "--",
    ]
    .map(String::from)
    .to_vec();
    let (held, shown) = (staging.path().to_path_buf(), staging.shown().to_path_buf());
    let (moved, link_to) = (home.join("moved"), outside.clone());
    let racer = std::thread::spawn(move || {
        wait_for("the build to start", || held.join("out/ready").exists());
        std::fs::rename(&shown, &moved).unwrap();
        std::os::unix::fs::symlink(&link_to, &shown).unwrap();
        std::fs::write(held.join("out/go"), "").unwrap();
        wait_for("the build's report", || held.join("out/done").exists());
        std::fs::remove_file(&shown).unwrap();
        std::fs::rename(&moved, &shown).unwrap();
        std::fs::write(held.join("out/back"), "").unwrap();
    });
    let built = lean.build(&["X".into()]);
    racer.join().unwrap();
    built.unwrap();
    assert_eq!(std::fs::read_to_string(build.join("lib/lean/X.olean")).unwrap(), "olean\n");
    assert_eq!(
        std::fs::read_to_string(staging.path().join("out/X.report.json")).unwrap(),
        "part\n"
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    // The step reads a sealed copy of the request: its write failed and the bytes are kept.
    assert_eq!(std::fs::read_to_string(staging.path().join("request.json")).unwrap(), text);
    assert!(!staging.path().join("out/overwrote").exists());
}

/// With the run's directory outside the home, as with a checkout outside it, a build's step reads
/// a sealed copy of the request at the run's fixed path: a command that changes the request by
/// the directory's own path still reads the bytes the run wrote there, the copy takes no write,
/// and the run's out directory, mounted from the handle passed for it, takes the command's writes
/// by either path. Started again with the request changed, the step refuses with its own status
/// and the command never runs.
#[test]
fn a_step_reads_a_sealed_copy_of_the_request() {
    if let Err(e) = solar_certify::sandbox::check_userns() {
        eprintln!("skipped: {e}");
        return;
    }
    // Outside /tmp, which the sandboxes replace, and outside the step's home.
    let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("home");
    let build = home.join("build");
    std::fs::create_dir_all(&build).unwrap();
    let staging = solar_certify::util::private_run_dir(&root, Path::new("runs"), "r").unwrap();
    for d in solar_certify::sandbox::RUN_OUTPUTS {
        staging.mkdir(d).unwrap();
    }
    let out = staging.open_dir("out").unwrap();
    let shown = staging.shown().to_path_buf();
    let text = whole_request(&shown);
    solar_certify::util::write(&shown.join("request.json"), &text).unwrap();
    let sha256 = solar_certify::util::sha256(text.as_bytes()).to_string();
    let script = "d=\"$0\"; m=/tmp/certify-run
printf changed > \"$d/request.json\" && echo changed by its path
grep -q certify_request \"$m/request.json\" && echo the copy is the request
(printf x > \"$m/request.json\") 2>/dev/null || echo the copy is read-only
echo by-name > \"$d/out/x\" && echo by-mount > \"$m/out/y\" && echo outputs written";
    let (fd, out_fd) = (staging.fd(), out.fd());
    let step = || {
        let mut cmd = Command::new(super::DRIVER);
        cmd.args(["step", "--rw"])
            .arg(&build)
            .args(["--run-fd", &fd.to_string(), "--request", "request.json"])
            .args(["--request-sha256", &sha256, "--output", &format!("out={out_fd}")])
            .args(["--unit", "t", "--", "sh", "-c", script])
            .arg(&shown)
            .env("HOME", &home)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // SAFETY: fcntl on the descriptors the test holds, so that the step inherits them.
        unsafe {
            cmd.pre_exec(move || {
                for fd in [fd, out_fd] {
                    if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        cmd.output().unwrap()
    };
    let ran = step();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap(),
        "changed by its path\nthe copy is the request\nthe copy is read-only\noutputs written\n"
    );
    assert_eq!(std::fs::read_to_string(shown.join("request.json")).unwrap(), "changed");
    assert_eq!(std::fs::read_to_string(shown.join("out/x")).unwrap(), "by-name\n");
    assert_eq!(std::fs::read_to_string(shown.join("out/y")).unwrap(), "by-mount\n");
    std::fs::remove_file(shown.join("out/x")).unwrap();
    let refused = step();
    assert_eq!(refused.status.code(), Some(solar_certify::step::REFUSED));
    assert_eq!(refused.stdout, b"");
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(stderr.contains("request.json is not the file the run wrote"), "{stderr}");
    assert!(!shown.join("out/x").exists());
}
