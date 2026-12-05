"""Tests of confine.py, the private session of an erc20_any run: a real user and mount namespace
over a synthetic snapshot, toolchain and certify executable, with a copy of the runner.

python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'
"""

import errno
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
    'echo $$ > "$SYNC/pid"; while [ ! -e "$SYNC/go" ]; do sleep 0.02; done; '
    'cat "$SEALED_ROOT/lib/A.olean" > "$WORK/seen"'
)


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

    def args(self, out, cmd, **over):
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
            [sys.executable, str(self.runner / "erc20_any" / "confine.py")]
            + [str(x) for k, v in a.items() for x in (f"--{k}", v)]
            + ["--", "bash", "-c", cmd]
        )

    def confine(self, out, cmd, env=None, **over):
        e = dict(os.environ, SYNC=str(self.sync), **(env or {}))
        return subprocess.run(
            self.args(out, cmd, **over),
            capture_output=True,
            text=True,
            check=False,
            env=e,
        )

    def start(self, out, cmd=WAIT):
        e = dict(os.environ, SYNC=str(self.sync))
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
            r = self.confine(self.a / "session", 'touch "$SYNC/ran"')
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
        marker = 'touch "$SYNC/ran"'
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


if __name__ == "__main__":
    unittest.main()
