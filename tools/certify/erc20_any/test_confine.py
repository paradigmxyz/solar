"""Tests of confine.py, the private session of an erc20_any run: a real user and mount namespace
over a synthetic snapshot, toolchain and certify executable, with a copy of the runner.

python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'
"""

import errno
import hashlib
import json
import mmap
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import plan
from test_plan import make_runner, sha_of


def namespaces():
    try:
        r = subprocess.run(
            ["unshare", "--user", "--map-root-user", "--mount", "true"],
            capture_output=True,
            check=False,
        )
    except OSError:
        return False
    return r.returncode == 0


# Waits for SYNC/go after writing its pid to SYNC/pid, then records what it reads.
WAIT = (
    'echo $$ > "$ERC20_ANY_SYNC/pid"; while [ ! -e "$ERC20_ANY_SYNC/go" ]; do sleep 0.02; done; '
    'cat "$SEALED_ROOT/lib/A.olean" > "$WORK/seen"'
)
# The solar of the --gen tests, a bash script: its bin-runtime is the SHA-256 of what it read on its
# standard input, and it records its arguments, its directory and the files there, and the
# variables and functions it has.
FAKE_SOLAR = r"""#!/usr/bin/bash
h=$(sha256sum | cut -c1-64)
printf '{"contracts": {"<stdin>:UniswapV2ERC20": {"bin-runtime": "%s"}}, "argv": "%s", "cwd": "%s", "files": "%s", "vars": "%s", "funcs": "%s"}\n' \
  "$h" "$0 $*" "$PWD" "$(ls -A)" "$(compgen -e | tr '\n' ' ')" "$(declare -F | tr '\n' ' ')"
"""
# gen.py in the runner copy for the --gen tests: --options prints the options; the check writes
# the statement, prints its variables and the flattened port it read, then runs EXTRA.
FAKE_GEN_PY = r"""import os, pathlib, sys
a = sys.argv[1:]
if a == ["--options"]:
    print("-Ogas\n--evm-version\nosaka")
    sys.exit(0)
out = pathlib.Path(a[a.index("--statement-out") + 1]).parent
flat = a[a.index("--flat") + 1]
pathlib.Path(out, "Statement.lean").write_text("Statement.lean\n")
print("vars", " ".join(sorted(os.environ)))
print("flat", pathlib.Path(flat).read_text().strip())
EXTRA
"""


@unittest.skipUnless(namespaces(), "no unprivileged user and mount namespaces")
class ConfineTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.tc = self.tmp / "toolchain"
        (self.tc / "bin").mkdir(parents=True)
        (self.tc / "bin" / "lean").write_text("#!/bin/sh\necho lean\n")
        os.chmod(self.tc / "bin" / "lean", 0o755)
        (self.tc / "lib").mkdir()
        (self.tc / "lib" / "libx.so.1").write_bytes(b"x")
        os.symlink("libx.so.1", self.tc / "lib" / "libx.so")
        self.runner = make_runner(self.tmp, self.tc)
        self.certify = self.tmp / "certify"
        self.certify.write_bytes(b"certify")
        self.solar = self.tmp / "solar"
        self.solar.write_text(FAKE_SOLAR)
        os.chmod(self.solar, 0o755)
        self.flat = self.tmp / "port" / "UniswapV2ERC20.sol"
        self.flat.parent.mkdir()
        self.flat.write_bytes(b"contract A {}\n")
        self.lean = self.tmp / "lean"
        self.lean.mkdir()
        self.p = self.tmp / "p"
        self.a = self.p / "a"
        self.seal(self.a, b"A")
        self.sync = self.tmp / "sync"
        self.sync.mkdir()
        time.sleep(plan.SETTLE)

    def tearDown(self):
        for d, _, fs in os.walk(self.tmp):
            os.chmod(d, 0o755)
            for f in fs:
                if not os.path.islink(os.path.join(d, f)):
                    os.chmod(os.path.join(d, f), 0o644)
        shutil.rmtree(self.tmp)

    def seal(self, out, data):
        build = out.parent / f"build-{out.name}-{data.decode()}"
        build.mkdir(parents=True)
        (build / "A.olean").write_bytes(data)
        out.mkdir(parents=True)
        rows = [{"module": "A", "path": str(build / "A.olean")}]
        (out / "closure.json").write_text(json.dumps({"ok": True, "modules": rows}))
        r = subprocess.run(
            [sys.executable, str(HERE / "plan.py"), "seal", str(out)]
            + ["--closure", str(out / "closure.json"), "--toolchain", str(self.tc)],
            capture_output=True,
            text=True,
            check=True,
        )
        (out / "sha").write_text(r.stdout.strip())

    def args(self, out, cmd, gen=False, **over):
        a = {
            "seal": self.a / "seal.json",
            "seal-sha": (self.a / "sha").read_text(),
            "toolchain": self.tc,
            "certify": self.certify,
            "certify-sha": sha_of(self.certify),
            "out": out,
        }
        a.update({k.replace("_", "-"): v for k, v in over.items()})
        return (
            [sys.executable, "-I", str(self.runner / "erc20_any" / "confine.py")]
            + [str(x) for k, v in a.items() for x in (f"--{k}", v)]
            + (["--gen"] if gen else [])
            + ["--", "bash", "-c", cmd]
        )

    def confine(self, out, cmd, env=None, gen=False, **over):
        e = dict(os.environ, ERC20_ANY_SYNC=str(self.sync), **(env or {}))
        return subprocess.run(
            self.args(out, cmd, gen, **over),
            capture_output=True,
            text=True,
            check=False,
            env=e,
        )

    def start(self, out, cmd=WAIT):
        e = dict(os.environ, ERC20_ANY_SYNC=str(self.sync))
        p = subprocess.Popen(
            self.args(out, cmd),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=e,
        )
        while (
            not (self.sync / "pid").exists()
            or not (self.sync / "pid").read_text().strip()
        ):
            self.assertIsNone(p.poll(), p.stderr.read() if p.poll() is not None else "")
            time.sleep(0.02)
        return p, int((self.sync / "pid").read_text())

    def finish(self, p):
        (self.sync / "go").touch()
        out, err = p.communicate(timeout=60)
        return p.returncode, out, err

    def test_session_reads_the_sealed_snapshot_and_publishes(self):
        out = self.a / "session"
        cmd = (
            'cat "$SEALED_ROOT/lib/A.olean" > "$WORK/seen" && echo "$LEAN_PATH" > "$WORK/path" '
            '&& "$LEAN" > "$WORK/lean" && cat "$CERTIFY" > "$WORK/certify" && echo printed'
        )
        r = self.confine(out, cmd)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "printed\n")
        self.assertEqual((out / "seen").read_bytes(), b"A")
        self.assertEqual(
            (out / "path").read_text(),
            f"{plan.SEALED_ROOT}/lib:{plan.SEALED_ROOT}/sys/lib/lean\n",
        )
        self.assertEqual((out / "lean").read_text(), "lean\n")
        self.assertEqual((out / "certify").read_bytes(), b"certify")
        self.assertEqual(
            (out / "seal.json").read_bytes(), (self.a / "seal.json").read_bytes()
        )
        self.assertEqual(
            sha_of(out / "toolchain.files"),
            (self.runner / "toolchain.sha256").read_text().strip(),
        )
        s = json.loads((out / "confine.json").read_text())
        self.assertEqual(s["root"], plan.ROOT)
        self.assertEqual(s["seal_sha256"], (self.a / "sha").read_text())
        self.assertIn("./erc20_any/confine.py", (out / "runner.files").read_text())
        for n in os.listdir(out):
            self.assertEqual(os.stat(out / n).st_mode & 0o222, 0, n)

    def test_a_parent_swapped_mid_session_changes_nothing_it_reads(self):
        # A parent swapped mid-session: while the session runs, the parent of the snapshot (and of OUT)
        # becomes another directory holding build B's sealed snapshot at the same paths. The
        # session still reads A through its mount and publishes into the directory it started in.
        b = self.tmp / "pb" / "a"
        self.seal(b, b"B")
        p, _ = self.start(self.a / "session")
        self.p.rename(self.tmp / "p-orig")
        (self.tmp / "pb").rename(self.p)
        self.assertEqual((self.a / "snapshot/lib/A.olean").read_bytes(), b"B")
        rc, _, err = self.finish(p)
        self.assertEqual(rc, 0, err)
        self.assertEqual((self.tmp / "p-orig/a/session/seen").read_bytes(), b"A")
        self.assertFalse((self.a / "session").exists())

    def test_a_shared_mapping_write_during_the_session_changes_nothing_it_reads(self):
        # A writable shared mapping of the sealed file, made before the session starts: written
        # while the command reads, then restored. The command reads the session's copy.
        f = self.a / "snapshot/lib/A.olean"
        os.chmod(f, 0o600)
        fd = os.open(f, os.O_RDWR)
        os.chmod(f, 0o400)
        m = mmap.mmap(fd, 1, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
        try:
            p, _ = self.start(self.a / "session")
            m[0:1] = b"B"
            m.flush()
            self.assertEqual(f.read_bytes(), b"B")
            rc, _, err = self.finish(p)
            m[0:1] = b"A"
            m.flush()
        finally:
            m.close()
            os.close(fd)
        self.assertEqual(rc, 0, err)
        self.assertEqual((self.a / "session" / "seen").read_bytes(), b"A")

    def test_a_shared_mapping_write_before_the_copy_is_refused(self):
        f = self.a / "snapshot/lib/A.olean"
        os.chmod(f, 0o600)
        fd = os.open(f, os.O_RDWR)
        os.chmod(f, 0o400)
        m = mmap.mmap(fd, 1, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
        try:
            m[0:1] = b"B"
            m.flush()
            r = self.confine(self.a / "session", 'touch "$ERC20_ANY_SYNC/ran"')
            m[0:1] = b"A"
            m.flush()
        finally:
            m.close()
            os.close(fd)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the snapshot's lib/A.olean is not the sealed one", r.stderr)
        self.assertFalse((self.sync / "ran").exists())
        self.assertFalse((self.a / "session").exists())

    def test_the_mounts_are_read_only_through_proc(self):
        p, pid = self.start(self.a / "session")
        try:
            for rel in (
                "sealed/lib/A.olean",
                "tc/bin/lean",
                "bin/certify",
                "runner/toolchain.sha256",
            ):
                with self.subTest(rel), self.assertRaises(OSError) as e:
                    open(f"/proc/{pid}/root{plan.ROOT}/{rel}", "r+b").close()
                self.assertIn(e.exception.errno, (errno.EROFS, errno.EACCES))
        finally:
            rc, _, err = self.finish(p)
        self.assertEqual(rc, 0, err)

    def test_a_toolchain_or_runner_change_during_the_session_changes_nothing_it_runs(
        self,
    ):
        cmd = (
            WAIT
            + ' && "$LEAN" > "$WORK/lean" && cat "$RUNNER/erc20_any/session.sh" > "$WORK/s"'
        )
        lean = self.tc / "bin" / "lean"
        sess = self.runner / "erc20_any" / "session.sh"
        old_lean, old_sess = lean.read_bytes(), sess.read_bytes()
        p, _ = self.start(self.a / "session", cmd)
        lean.write_text("#!/bin/sh\necho other\n")
        sess.write_bytes(b"other")
        rc, _, err = self.finish(p)
        lean.write_bytes(old_lean)
        sess.write_bytes(old_sess)
        self.assertEqual(rc, 0, err)
        self.assertEqual((self.a / "session" / "lean").read_text(), "lean\n")
        self.assertEqual((self.a / "session" / "s").read_bytes(), old_sess)

    def test_the_command_has_no_capabilities(self):
        cmd = (
            'grep ^CapEff: /proc/self/status > "$WORK/caps"; '
            'mount -o remount,rw "$SEALED_ROOT" 2> "$WORK/remount" && echo remounted; '
            'touch "$SEALED_ROOT/x" 2>> "$WORK/remount"; true'
        )
        r = self.confine(self.a / "session", cmd)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "")
        out = self.a / "session"
        self.assertEqual((out / "caps").read_text().split(), ["CapEff:", "0" * 16])
        self.assertIn("Read-only file system", (out / "remount").read_text())

    def test_a_failed_command_publishes_nothing(self):
        r = self.confine(self.a / "session", 'echo x > "$WORK/x"; exit 3')
        self.assertEqual(r.returncode, 1)
        self.assertIn("the command exited 3", r.stderr)
        self.assertFalse((self.a / "session").exists())
        self.assertEqual((self.a / "session.failed" / "x").read_text(), "x\n")

    def test_wrong_inputs_are_refused_before_the_command(self):
        marker = 'touch "$ERC20_ANY_SYNC/ran"'
        (self.tmp / "other").write_bytes(b"other")
        for why, over, msg in [
            (
                "certify",
                {"certify_sha": "0" * 64},
                "the certify executable is not the one",
            ),
            ("seal", {"seal_sha": "0" * 64}, "is not the seal with SHA-256"),
        ]:
            with self.subTest(why):
                r = self.confine(self.a / f"s-{why}", marker, **over)
                self.assertEqual(r.returncode, 1)
                self.assertIn(msg, r.stderr)
        (self.tc / "lib" / "extra").write_bytes(b"e")
        r = self.confine(self.a / "s-tc", marker)
        self.assertIn("is not the one toolchain.sha256 records", r.stderr)
        (self.tc / "lib" / "extra").unlink()
        os.symlink("/etc/passwd", self.tc / "lib" / "out.so")
        r = self.confine(self.a / "s-link", marker)
        self.assertIn("links outside", r.stderr)
        (self.tc / "lib" / "out.so").unlink()
        f = self.a / "snapshot/lib/A.olean"
        os.chmod(f, 0o600)
        f.write_bytes(b"Z")
        os.chmod(f, 0o400)
        r = self.confine(self.a / "s-snap", marker)
        self.assertIn("the snapshot's lib/A.olean is not the sealed one", r.stderr)
        self.assertFalse((self.sync / "ran").exists())

    def test_an_existing_or_covered_out_is_refused(self):
        (self.a / "session").mkdir()
        r = self.confine(self.a / "session", "true")
        self.assertIn("exists", r.stderr)
        r = self.confine(pathlib.Path("/var/tmp/erc20_any-test-out"), "true")
        self.assertIn("is under /var/tmp", r.stderr)
        r = self.confine(self.a / "s2", "true", env={"ERC20_ANY_CONFINED": "1"})
        self.assertIn("already in a session", r.stderr)

    def gen(self, out, extra="", cmd='touch "$ERC20_ANY_SYNC/ran"', env=None, **over):
        (self.runner / "erc20_any" / "gen.py").write_text(
            FAKE_GEN_PY.replace("EXTRA", extra)
        )
        a = {
            "solar": self.solar,
            "solar_sha": sha_of(self.solar),
            "flat": self.flat,
            "flat_sha": sha_of(self.flat),
        }
        a.update(over)
        e = {"ERC20_ANY_LEAN": str(self.lean), **(env or {})}
        return self.confine(out, cmd, env=e, gen=True, **a)

    def test_the_generation_step_compiles_sealed_copies_of_solar_and_the_port(self):
        # Solar reads the session's copy of the port on its standard input, from an empty
        # directory, with PATH and LANG alone: its runtime is the SHA-256 of the bytes the session
        # recorded. A write to the port outside during the step does not reach the copy gen.py
        # reads, and neither copy can be written.
        solar = f"{plan.ROOT}/bin/solar"
        extra = (
            f"pathlib.Path({str(self.flat)!r}).write_text('contract B {{}}')\n"
            f"for x in (flat, {solar!r}):\n"
            "    try:\n"
            "        os.chmod(x, 0o755)\n"
            "    except OSError as e:\n"
            "        print(e.strerror)\n"
        )
        r = self.gen(self.a / "session", extra)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.a / "session"
        emit = json.loads((out / "fresh.json").read_text())
        a = hashlib.sha256(b"contract A {}\n").hexdigest()
        self.assertEqual(
            emit["contracts"], {"<stdin>:UniswapV2ERC20": {"bin-runtime": a}}
        )
        self.assertEqual(
            emit["argv"], f"{solar} -Ogas --evm-version osaka --emit bin-runtime -"
        )
        self.assertEqual(
            (emit["cwd"], emit["files"], emit["funcs"]),
            (f"{plan.ROOT}/gen/tmp", "", ""),
        )
        self.assertEqual(
            set(emit["vars"].split()) - {"PWD", "SHLVL", "_", "OLDPWD"},
            {"PATH", "LANG"},
        )
        log = (out / "gen_check.log").read_text().splitlines()
        self.assertEqual(log[0], "vars FLAT_SHA256 HOME LANG PATH TMPDIR")
        self.assertEqual(log[1], "flat contract A {}")
        self.assertEqual(log.count("Read-only file system"), 2, log)
        self.assertRegex(
            (out / "steps").read_text(), r"^gen_check exit=0 peak_rss_kb=[0-9]+ "
        )
        s = json.loads((out / "confine.json").read_text())
        self.assertEqual(s["solar_sha256"], sha_of(self.solar))
        self.assertEqual(s["flat_sha256"], a)
        self.assertEqual(
            {n: v["path"] for n, v in s["system"].items()}, confine_module().SYSTEM
        )

    def test_no_hook_of_the_callers_environment_reaches_the_session(self):
        # Shell, loader and python hooks and a PATH of the caller's, each of which would run code
        # in a bash or python process of the session or replace a program it runs: none of them
        # runs, solar still reads the port's bytes, and CMD has no function or hook variable.
        sync = self.sync
        hook = self.tmp / "hook.sh"
        hook.write_text(
            f"touch {sync}/hooked-$$; sha256sum() {{ echo 0; }}; cd() {{ builtin cd /; }}\n"
        )
        fake = self.tmp / "fakebin"
        fake.mkdir()
        for n in (
            "bash",
            "python3",
            "sha256sum",
            "unshare",
            "setpriv",
            "time",
            "mount",
            "umount",
        ):
            (fake / n).write_text(f"#!/bin/sh\ntouch {sync}/fakebin-{n}\nexit 1\n")
            os.chmod(fake / n, 0o755)
        site = self.tmp / "site"
        site.mkdir()
        (site / "sitecustomize.py").write_text(f"open({str(sync)!r} + '/site', 'w')\n")
        env = {
            "BASH_ENV": str(hook),
            "ENV": str(hook),
            "BASH_FUNC_sha256sum%%": "() { echo 0; }",
            "BASH_FUNC_cd%%": "() { builtin cd /; }",
            "PROMPT_COMMAND": f"touch {sync}/prompt",
            "CDPATH": str(self.tmp),
            "SHELLOPTS": "xtrace",
            "BASHOPTS": "xpg_echo",
            "PATH": f"{fake}:{os.environ['PATH']}",
            "PYTHONPATH": str(site),
            "PYTHONSTARTUP": str(site / "sitecustomize.py"),
            "LD_LIBRARY_PATH": str(fake),
        }
        cmd = 'declare -F > "$WORK/funcs"; compgen -e | sort > "$WORK/vars"; touch "$ERC20_ANY_SYNC/ran"'
        r = self.gen(self.a / "session", cmd=cmd, env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(sorted(os.listdir(sync)), ["ran"])
        self.assertNotIn("\n+ ", "\n" + r.stderr)
        out = self.a / "session"
        emit = json.loads((out / "fresh.json").read_text())
        a = hashlib.sha256(b"contract A {}\n").hexdigest()
        self.assertEqual(emit["contracts"]["<stdin>:UniswapV2ERC20"]["bin-runtime"], a)
        self.assertEqual(emit["funcs"], "")
        self.assertEqual((out / "funcs").read_text(), "")
        got = set((out / "vars").read_text().split())
        self.assertFalse(got & set(env) - {"PATH"}, got)
        self.assertEqual(os.environ.get("ERC20_ANY_SYNC"), None)

    def test_a_generation_step_without_or_with_other_solar_or_port_is_refused(self):
        for why, over, msg in [
            ("solar", {"solar_sha": "0" * 64}, "the solar executable is not the one"),
            ("flat", {"flat_sha": "0" * 64}, "the flattened port is not the one"),
        ]:
            with self.subTest(why):
                r = self.gen(self.a / f"s-{why}", **over)
                self.assertEqual(r.returncode, 1)
                self.assertIn(msg, r.stderr)
                self.assertFalse((self.sync / "ran").exists())
        r = self.confine(self.a / "s-none", "true", gen=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("--solar", r.stderr)

    def test_the_generation_step_runs_first_and_its_outputs_alone_reach_work(self):
        cmd = 'ls "$WORK" > "$WORK/listing"; cat "$WORK/Statement.lean" > "$WORK/seen"'
        r = self.gen(self.a / "session", cmd=cmd)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.a / "session"
        self.assertEqual((out / "seen").read_text(), "Statement.lean\n")
        s = json.loads((out / "confine.json").read_text())
        self.assertEqual(s["gen"], {n: sha_of(out / n) for n in confine_gen_out()})
        for n in confine_gen_out():
            self.assertIn(n, (out / "listing").read_text().split())

    def test_the_generation_step_writes_nowhere_else(self):
        # Its only writable place is its own tmpfs: the session's root, and so a WORK made before
        # the command, is read-only to it.
        root = plan.ROOT
        extra = (
            "import subprocess\n"
            f"for f in (lambda: os.mkdir({root + '/work'!r}), lambda: open({root + '/planted'!r}, 'w')):\n"
            "    try:\n"
            "        f()\n"
            "    except OSError as e:\n"
            "        print(e.strerror)\n"
            "r = subprocess.run(['mount', '-o', 'remount,rw', '/var/tmp'], capture_output=True, text=True)\n"
            "print(r.stderr.strip())\n"
        )
        cmd = 'ls "$WORK" > "$WORK/listing"; cp "$WORK/gen_check.log" "$WORK/log"'
        r = self.gen(self.a / "session", extra, cmd)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.a / "session"
        log = (out / "log").read_text()
        self.assertEqual(log.count("Read-only file system"), 2, log)
        self.assertIn("mount: /var/tmp: permission denied", log)
        self.assertNotIn("planted", (out / "listing").read_text())

    def test_a_generation_step_with_other_outputs_or_a_failure_is_refused(self):
        for why, extra, msg in [
            (
                "extra",
                'pathlib.Path(out, "extra").write_text("y")',
                "the generation step wrote",
            ),
            (
                "missing",
                'os.remove(pathlib.Path(out, "Statement.lean"))',
                "the generation step wrote",
            ),
            ("exit", "sys.exit(4)", "the generation step exited 4"),
        ]:
            with self.subTest(why):
                r = self.gen(self.a / f"s-{why}", extra)
                self.assertEqual(r.returncode, 1)
                self.assertIn(msg, r.stderr)
                self.assertFalse((self.sync / "ran").exists())
        bad = self.tmp / "bad-solar"
        bad.write_text("#!/bin/sh\nexit 3\n")
        os.chmod(bad, 0o755)
        r = self.gen(self.a / "s-solar", solar=bad, solar_sha=sha_of(bad))
        self.assertEqual(r.returncode, 1)
        self.assertIn("solar exited 3", r.stderr)
        self.assertFalse((self.sync / "ran").exists())

    def test_a_process_the_generation_step_leaves_behind_is_killed(self):
        # A background process outlives the step only until its PID namespace ends with it.
        extra = (
            "import subprocess\n"
            f"subprocess.Popen(['bash', '-c', 'sleep 1; touch {self.sync}/late'], start_new_session=True,"
            " stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
        )
        r = self.gen(
            self.a / "session", extra, cmd='sleep 2; ls "$ERC20_ANY_SYNC" > "$WORK/s"'
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        time.sleep(1)
        self.assertFalse((self.sync / "late").exists())

    def test_a_generation_output_the_command_changes_is_refused(self):
        for n, cmd in [
            (
                "Statement.lean",
                'chmod u+w "$WORK/Statement.lean"; echo x >> "$WORK/Statement.lean"',
            ),
            ("steps", 'echo "gen_check exit=0" > "$WORK/steps"'),
        ]:
            with self.subTest(n):
                r = self.gen(self.a / f"s-{n}", cmd=cmd)
                self.assertEqual(r.returncode, 1)
                self.assertIn(f"the generation step's {n} changed", r.stderr)

    def test_the_command_appends_its_steps_to_the_generation_step(self):
        r = self.gen(self.a / "session", cmd='echo "bind exit=0" >> "$WORK/steps"')
        self.assertEqual(r.returncode, 0, r.stderr)
        steps = (self.a / "session" / "steps").read_text().splitlines()
        self.assertEqual(steps[-1], "bind exit=0")
        self.assertGreater(len(steps), 1)

    def test_the_session_runs_the_checked_python_whatever_started_it(self):
        # confine.py started by a writable copy of the interpreter, which a process of the user
        # could replace at any time: the session in the namespace runs SYSTEM's python3, the one
        # checked before it, never the interpreter that started confine.py.
        alias = self.tmp / "alias" / "python3"
        alias.parent.mkdir()
        shutil.copy2(os.path.realpath(sys.executable), alias)
        out = self.a / "session"
        args = self.args(out, "true")
        args[0] = str(alias)
        e = dict(os.environ, ERC20_ANY_SYNC=str(self.sync))
        r = subprocess.run(args, capture_output=True, text=True, check=False, env=e)
        self.assertEqual(r.returncode, 0, r.stderr)
        s = json.loads((out / "confine.json").read_text())
        self.assertEqual(
            s["python"], os.path.realpath(confine_module().SYSTEM["python3"])
        )


def confine_module():
    sys.dont_write_bytecode = True
    import confine

    return confine


def confine_gen_out():
    return confine_module().GEN_OUT


if __name__ == "__main__":
    unittest.main()
