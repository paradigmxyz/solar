#!/usr/bin/env python3
"""Runs the steps of an erc20_any run that read the sealed snapshot in a private session, where
no other process can rename, swap or write what they import.

    confine.py --seal SEAL_JSON --seal-sha SHA256 --toolchain DIR --certify BIN
               --certify-sha SHA256 --out DIR -- CMD...

The session is a new user and mount namespace (util-linux unshare). In it, a fresh tmpfs covers
/var/tmp and holds the session's root, ROOT (plan.ROOT): the sealed snapshot at ROOT/sealed, the
toolchain at ROOT/tc, the certify executable at ROOT/bin/certify and this runner's directory
(tools/certify) at ROOT/runner, each a read-only bind mount, plus ROOT/work and ROOT/tmp for the
command's output and temporary files. A bind mount holds the directory or file it was made from,
not its path, so renaming or replacing a parent outside changes nothing the session reads; no
process outside can reach ROOT by any path, since the mounts exist only in the session's
namespace, and every ancestor of ROOT (/, /var, /var/tmp) is root's, so nobody else can rename
them. The session checks, through the mounts and before CMD runs:

* the snapshot is exactly the sealed files and directories, with their bytes and stamps (plan.py
  seal_problems on ROOT/sealed): the stamps hold the inode, so a directory other than the sealed
  one is refused, and the ctime, so a write before or during the session, then restored, is too;
* the toolchain's file list has the SHA-256 tools/certify/toolchain.sha256 records (as
  toolchain_digest.sh computes it), the certify executable has --certify-sha, and the runner's
  files are hashed; each file's and directory's stamp is taken before and after it is hashed and
  must not change, and no ctime may be within SETTLE of the clock (a write in the same tick would
  keep it).

WORK also gets seal.json, the seal's bytes the session checked, for the command to read instead
of the seal's path. CMD then runs with RUNNER, CERTIFY, LEAN, TC, WORK, TMPDIR and SEALED_ROOT naming the session's
paths, LEAN_PATH set to the snapshot's lib and sys/lib/lean and LEAN_SYSROOT to its sys, and
LEAN_SRC_PATH and CERTIFY_TRUSTED_ROOTS unset; lean's own toolchain is ROOT/tc, for a module the
snapshot does not hold. Before CMD, WORK holds toolchain.files and runner.files (the lists the
session hashed) and confine.json (what it checked). After CMD the snapshot is checked again in
full, and every stamp of the toolchain, the certify executable and the runner must be unchanged.
Only when CMD exited 0 and every check held are WORK's files copied to OUT, a new directory, each
created exclusively and read-only and checked against its digest; otherwise they go to OUT.failed
for diagnosis, OUT is not created, and confine.py exits 1. OUT must not exist yet.

What the session does not stop: a process of the same user that can ptrace the session's
processes (the kernel lets it read and write their memory and reach their files through
/proc/PID/root; the snapshot, toolchain, certify and runner mounts are read-only even there).
Run the checks where no other process of the user runs.
"""

import hashlib
import json
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
# No bytecode cache is written into the runner, whose files the session stamps.
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import plan

ROOT = plan.ROOT
COVER = os.path.dirname(ROOT)


def fail(msg):
    print(f"confine: refused: {msg}", file=sys.stderr)
    sys.exit(1)


def opt(args, flag):
    if flag not in args or args.index(flag) + 1 >= len(args):
        fail(f"confine.py needs {flag}")
    return args[args.index(flag) + 1]


def parse(argv):
    if "--" not in argv:
        fail("usage: confine.py --seal ... --out DIR -- CMD...")
    i = argv.index("--")
    head, cmd = argv[:i], argv[i + 1 :]
    if not cmd:
        fail("no command")
    a = {
        k: opt(head, f"--{k}")
        for k in ("seal", "seal-sha", "toolchain", "certify", "certify-sha", "out")
    }
    for k in ("seal", "toolchain", "certify", "out"):
        a[k] = os.path.realpath(a[k])
    return a, cmd


def root_owned(path):
    """Whether only root can rename PATH's entries: owned by root, writable by nobody else."""
    st = os.stat(path)
    return st.st_uid == 0 and not st.st_mode & 0o022


def outside(a):
    """Checks what the session needs, then runs this script inside a new user and mount
    namespace."""
    for p in ("/", os.path.dirname(COVER)):
        if not root_owned(p):
            fail(f"{p} is not root's alone: the session's root could be renamed")
    st = os.stat(COVER)
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != 0:
        fail(
            f"{COVER} is not a directory of root's (the session mounts its tmpfs there)"
        )
    for k in ("seal", "toolchain", "certify", "out"):
        if a[k] == COVER or a[k].startswith(COVER + "/"):
            fail(f"{a[k]} is under {COVER}, which the session covers")
    cwd = os.getcwd()
    if cwd == COVER or cwd.startswith(COVER + "/"):
        fail(f"the working directory is under {COVER}, which the session covers")
    if os.path.lexists(a["out"]) or os.path.lexists(a["out"] + ".failed"):
        fail(f"{a['out']} exists: a session's output is never written over another")
    parent = os.path.dirname(a["out"])
    if not os.path.isdir(parent) or not os.access(parent, os.W_OK):
        fail(f"{parent} is not a writable directory")
    if shutil.which("unshare") is None or shutil.which("mount") is None:
        fail("util-linux unshare and mount are needed for the private session")
    r = subprocess.run(
        [
            "unshare",
            "--user",
            "--map-root-user",
            "--mount",
            "--propagation",
            "private",
            "--",
            sys.executable,
            str(HERE / "confine.py"),
            "--inside",
            *sys.argv[1:],
        ],
        check=False,
    )
    sys.exit(r.returncode)


def mount(*args):
    r = subprocess.run(["mount", *args], capture_output=True, text=True, check=False)
    if r.returncode != 0:
        fail(f"mount {' '.join(args)}: {r.stderr.strip()}")


def bind(src, dst):
    """A read-only bind mount of SRC at DST."""
    mount("--bind", src, dst)
    mount("-o", "remount,ro,bind", dst)


def tree(root):
    """Every directory, regular file and symlink under ROOT (relative), refusing anything else
    and a symlink that does not resolve to a regular file under ROOT (toolchain_digest.sh lists
    regular files alone)."""
    dirs, files = ["."], []
    for d, ds, fs in os.walk(root):
        for n in ds + fs:
            p = os.path.join(d, n)
            rel = os.path.relpath(p, root)
            m = os.lstat(p).st_mode
            if stat.S_ISDIR(m):
                dirs.append(rel)
            elif stat.S_ISREG(m):
                files.append(rel)
            elif stat.S_ISLNK(m):
                to = os.path.realpath(p)
                if not to.startswith(root + "/") or not os.path.isfile(to):
                    fail(f"{p} links outside {root} or to no regular file")
                dirs.append(rel)
            else:
                fail(f"{p} is not a regular file or directory")
    return dirs, sorted(files, key=os.fsencode)


def stamps(root, rels):
    return {r: plan.stamp(os.path.join(root, r)) for r in rels}


def recent(st, now):
    return [r for r, s in st.items() if s[6] > now - plan.SETTLE * 1e9]


def pinned_tree(root, what):
    """Hashes every file under ROOT between two stamps of every entry, which must agree, and
    returns (stamps, the toolchain_digest.sh-style file list)."""
    dirs, files = tree(root)
    now = time.time_ns()
    before = stamps(root, dirs + files)
    if bad := recent(before, now):
        fail(f"{what}: {bad[0]} changed within {plan.SETTLE} s")
    body = "".join(f"{plan.digest(os.path.join(root, r))}  ./{r}\n" for r in files)
    if stamps(root, dirs + files) != before or tree(root) != (dirs, files):
        fail(f"{what} changed while it was hashed")
    return before, body


def pinned_file(path, sha, what):
    now = time.time_ns()
    before = plan.stamp(path)
    if before[6] > now - plan.SETTLE * 1e9:
        fail(f"{what} changed within {plan.SETTLE} s")
    if plan.digest(path) != sha or plan.stamp(path) != before:
        fail(f"{what} is not the one with SHA-256 {sha}")
    return before


def publish(work, parent_fd, name):
    """Copies WORK's files to NAME, a new directory in the directory PARENT_FD (OUT's parent,
    opened when the session started, so a rename of it since does not move the output), each file
    created exclusively and read-only and checked against its digest."""
    names = sorted(os.listdir(work))
    for n in names:
        if not stat.S_ISREG(os.lstat(os.path.join(work, n)).st_mode):
            fail(f"{n} in the session's output is not a regular file")
    os.mkdir(name, 0o755, dir_fd=parent_fd)
    out_fd = os.open(
        name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent_fd
    )
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
    for n in names:
        h = hashlib.sha256()
        with (
            open(os.path.join(work, n), "rb") as r,
            os.fdopen(os.open(n, flags, 0o444, dir_fd=out_fd), "wb") as w,
        ):
            for chunk in iter(lambda: r.read(1 << 20), b""):
                h.update(chunk)
                w.write(chunk)
        if h.hexdigest() != plan.digest(os.path.join(work, n)):
            fail(f"{n} changed while it was published")
    return names


def inside(a, cmd):
    parent_fd = os.open(os.path.dirname(a["out"]), os.O_RDONLY | os.O_DIRECTORY)
    seal_body = pathlib.Path(a["seal"]).read_bytes()
    if hashlib.sha256(seal_body).hexdigest() != a["seal-sha"]:
        fail(f"{a['seal']} is not the seal with SHA-256 {a['seal-sha']}")
    s = json.loads(seal_body)
    if s.get("schema") != plan.SEAL_SCHEMA:
        fail(f"{a['seal']} is not an {plan.SEAL_SCHEMA} seal")
    mount("-t", "tmpfs", "-o", "mode=0700", "erc20_any", COVER)
    sealed, tc, cert, runner = (
        f"{ROOT}/sealed",
        f"{ROOT}/tc",
        f"{ROOT}/bin/certify",
        f"{ROOT}/runner",
    )
    work, tmp = f"{ROOT}/work", f"{ROOT}/tmp"
    for d in (ROOT, sealed, tc, f"{ROOT}/bin", runner, work, tmp):
        os.mkdir(d, 0o700)
    open(cert, "x").close()
    bind(s["snapshot"], sealed)
    bind(a["toolchain"], tc)
    bind(a["certify"], cert)
    bind(str(HERE.parent), runner)
    if bad := plan.seal_problems(s, sealed):
        fail(f"the snapshot is not the sealed one ({len(bad)}): " + "; ".join(bad[:10]))
    tc_st, tc_list = pinned_tree(tc, "the toolchain")
    record = pathlib.Path(runner, "toolchain.sha256").read_text().strip()
    tc_sha = hashlib.sha256(tc_list.encode()).hexdigest()
    if tc_sha != record:
        fail(f"the toolchain {a['toolchain']} is not the one toolchain.sha256 records")
    cert_st = pinned_file(cert, a["certify-sha"], "the certify executable")
    run_st, run_list = pinned_tree(runner, "the runner")
    pathlib.Path(work, "seal.json").write_bytes(seal_body)
    pathlib.Path(work, "toolchain.files").write_text(tc_list)
    pathlib.Path(work, "runner.files").write_text(run_list)
    session = {
        "root": ROOT,
        "seal": a["seal"],
        "seal_sha256": a["seal-sha"],
        "snapshot": s["snapshot"],
        "toolchain": a["toolchain"],
        "toolchain_list_sha256": tc_sha,
        "certify": a["certify"],
        "certify_sha256": a["certify-sha"],
        "runner": str(HERE.parent),
        "runner_list_sha256": hashlib.sha256(run_list.encode()).hexdigest(),
    }
    pathlib.Path(work, "confine.json").write_text(
        json.dumps(session, indent=1, sort_keys=True) + "\n"
    )
    env = {
        k: v
        for k, v in os.environ.items()
        if k
        not in ("LEAN_SRC_PATH", "CERTIFY_TRUSTED_ROOTS", "LEAN_PATH", "LEAN_SYSROOT")
    }
    env.update(
        ERC20_ANY_CONFINED="1",
        PYTHONDONTWRITEBYTECODE="1",
        RUNNER=runner,
        CERTIFY=cert,
        LEAN=f"{tc}/bin/lean",
        TC=tc,
        WORK=work,
        TMPDIR=tmp,
        SEALED_ROOT=sealed,
        LEAN_PATH=f"{sealed}/lib:{sealed}/sys/lib/lean",
        LEAN_SYSROOT=f"{sealed}/sys",
    )
    rc = subprocess.run(cmd, env=env, check=False).returncode
    bad = [f"the command exited {rc}"] if rc != 0 else []
    bad += [f"snapshot: {x}" for x in plan.seal_problems(s, sealed)]
    for what, root, st in (("toolchain", tc, tc_st), ("runner", runner, run_st)):
        dirs, files = tree(root)
        if stamps(root, dirs + files) != st:
            bad.append(f"the {what} was modified during the session")
    if plan.stamp(cert) != cert_st:
        bad.append("the certify executable was modified during the session")
    if bad:
        failed = os.path.basename(a["out"]) + ".failed"
        os.mkdir(failed, 0o755, dir_fd=parent_fd)
        for n in os.listdir(work):
            p = os.path.join(work, n)
            if stat.S_ISREG(os.lstat(p).st_mode):
                with (
                    open(p, "rb") as r,
                    os.fdopen(
                        os.open(
                            f"{failed}/{n}",
                            os.O_WRONLY | os.O_CREAT | os.O_EXCL,
                            0o644,
                            dir_fd=parent_fd,
                        ),
                        "wb",
                    ) as w,
                ):
                    shutil.copyfileobj(r, w)
        failed = a["out"] + ".failed"
        fail("; ".join(bad[:10]) + f" (the session's files are in {failed})")
    names = publish(work, parent_fd, os.path.basename(a["out"]))
    print(
        f"confine: {len(s['files'])} sealed files, {tc_list.count(chr(10))} toolchain files and "
        f"the certify executable held before and after; {len(names)} files to {a['out']}",
        file=sys.stderr,
    )


def main():
    argv = sys.argv[1:]
    if argv[:1] == ["--inside"]:
        a, cmd = parse(argv[1:])
        if os.environ.get("ERC20_ANY_CONFINED"):
            fail("already in a session")
        inside(a, cmd)
    else:
        a, cmd = parse(argv)
        outside(a)


if __name__ == "__main__":
    main()
