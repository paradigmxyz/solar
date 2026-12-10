#!/usr/bin/env python3
"""Runs the steps of an erc20_any run that read the sealed snapshot in a private session, on
copies of every byte they read that no other process can reach.

    confine.py --seal SEAL_JSON --seal-sha SHA256 --toolchain DIR --certify BIN
               --certify-sha SHA256 --out DIR
               [--gen --solar BIN --solar-sha SHA256 --flat FILE --flat-sha SHA256] -- CMD...

The session is a new user and mount namespace (util-linux unshare). In it, a fresh tmpfs covers
/var/tmp and holds the session's root, ROOT (plan.ROOT), and on it four more fresh tmpfs (five with
--gen, see below): the sealed snapshot at ROOT/sealed, the toolchain at ROOT/tc, the certify
executable at ROOT/bin/certify and this runner's directory (tools/certify) at ROOT/runner, plus
ROOT/work and ROOT/tmp for the command's output and temporary files. Nothing at ROOT is a mount of
the files outside: the session copies each file it uses into a new file it creates on its own tmpfs,
hashing the bytes as it writes them, and checks those digests, before CMD runs:

* each file of the snapshot against the seal (plan.py seal_problems on the copy, which must be
  exactly the sealed files and directories);
* the toolchain's file list, with the digest of each copied file taken from the copy (and of each
  other file from the original), against tools/certify/toolchain.sha256 (as toolchain_digest.sh
  computes it). The copy holds bin and lib/lean without the static libraries: what lean, certify
  and the replay load. A symlink is copied as itself and must be relative and resolve to a regular
  file inside its tree;
* the certify executable against --certify-sha; the runner's files are hashed as copied (from the
  runner copy, the scripts, plan.py and toolchain.sha256 the session uses).

A tmpfs file the session created exists only in the session's mount namespace, so no process
outside has a descriptor or a mapping of it, and no rename, write, shared mapping or new link to
the originals outside changes it: whatever an original held while it was copied, the session uses
the copy, and the copy's digest is what was checked. These tmpfs are then remounted read-only
and CMD runs without capabilities (setpriv: an empty bounding set, no inheritable or ambient
capabilities and no_new_privs), so it cannot remount them writable or mount anything.

With --gen, the session also copies the solar executable to ROOT/bin/solar and the flattened port
to ROOT/src/UniswapV2ERC20.sol, a fifth fresh tmpfs, checking each copy against --solar-sha and
--flat-sha, and hashes both again once their tmpfs are read-only: the generation step compiles
that copy with that solar (below), so solar and gen.py read the same frozen bytes, whatever the
checkout's file holds while the session runs. confine.json records both digests (solar_sha256,
flat_sha256), and after CMD ROOT/src must still be read-only too.

With --gen, the generation runs first, from this script, never through a shell: in a new PID
namespace for each of its two processes, without capabilities, with the session's root read-only
and a fresh tmpfs at ROOT/gen its only writable place (ROOT/gen/out its output, ROOT/gen/tmp its
TMPDIR). The session reads its copy of the flattened port once, checks those bytes against
--flat-sha and gives exactly them to its copy of solar on its standard input (solar ... -), from
the empty ROOT/gen/tmp, with gen.py --options's options, its stdout to fresh.json: the digest the
session records is of the bytes solar read, and solar opens no source file. Then GNU time runs
gen.py --check --flat on that same copy (python3 -I, from the runner copy, in ERC20_ANY_LEAN),
which writes the statement module it generated (Statement.lean), its output to gen_check.log;
the session appends its step line to steps. When each process exits, every process it started is
killed with its namespace. Only then are ROOT/work and ROOT/tmp made, and exactly its outputs
(GEN_OUT: fresh.json, Statement.lean, gen_check.log, gen_check.time and steps) are copied from
ROOT/gen/out into WORK, their digests recorded in confine.json; both processes must exit 0 and
nothing else may be written there. After CMD those files must still hold those digests, except
that steps, which CMD's steps append to, need only still begin with the generation step's bytes.

No process of the session gets the caller's environment: the generation's processes get PATH
(/usr/bin:/bin), LANG and, for gen.py, FLAT_SHA256, TMPDIR and HOME; CMD gets the session's
variables below, PATH, LANG, HOME, and of the caller's only the ERC20_ANY_ variables and KEEP. So
no shell or loader hook of the caller (BASH_ENV, ENV, BASH_FUNC_*, PROMPT_COMMAND, CDPATH,
SHELLOPTS, BASHOPTS, LD_*), no PYTHON variable and no PATH of the caller's reaches them, nor the
session's own python, which runs with -I. The programs the session starts are SYSTEM's, by
absolute path (this script itself runs in the namespace as SYSTEM's python3, whichever
interpreter started it, and checks that it does): each must be root's, in directories of root's alone (checked before the session),
and their digests go into confine.json and are checked again after CMD; a CMD of bash runs as
SYSTEM's bash --noprofile --norc.

WORK also gets seal.json, the seal's bytes the session checked, for the command to read instead
of the seal's path. CMD then runs with RUNNER, CERTIFY, LEAN, TC, WORK, TMPDIR and SEALED_ROOT
naming the session's paths, LEAN_PATH set to the snapshot's lib and sys/lib/lean and LEAN_SYSROOT to
its sys, and LEAN_SRC_PATH and CERTIFY_TRUSTED_ROOTS unset; lean's own toolchain is ROOT/tc, for a
module the snapshot does not hold. Before CMD, WORK holds toolchain.files and runner.files (the
lists the session hashed) and confine.json (what it checked). After CMD those tmpfs must still
be read-only and the snapshot's copy is checked again in full. Only when CMD exited 0 and every
check held are WORK's files copied to OUT, a new directory, each created exclusively and
read-only and checked against its digest; otherwise they go to OUT.failed for diagnosis, OUT is
not created, and confine.py exits 1. OUT must not exist yet.

The copies are memory: the snapshot, the toolchain's bin and lib/lean and the runner.

What the session does not stop: a process of the same user that can ptrace the session's
processes (the kernel lets it read and write their memory and reach their files through
/proc/PID/root; those tmpfs are read-only even there, ROOT/work is not). Run the checks where
no other process of the user runs.
"""

import hashlib
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
# No bytecode cache is written into the runner.
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import plan

ROOT = plan.ROOT
COVER = os.path.dirname(ROOT)
# What the generation step (--gen) writes, copied into WORK.
GEN_OUT = ("fresh.json", "Statement.lean", "gen_check.log", "gen_check.time", "steps")
# The command runs without any capability in the session's user namespace.
# The programs the session starts, by absolute path, never from the caller's PATH.
SYSTEM = {
    "bash": "/usr/bin/bash",
    "mount": "/usr/bin/mount",
    "python3": "/usr/bin/python3",
    "setpriv": "/usr/bin/setpriv",
    "time": "/usr/bin/time",
    "umount": "/usr/bin/umount",
    "unshare": "/usr/bin/unshare",
}
# The PATH of every process of the session.
PATH = "/usr/bin:/bin"
# What CMD keeps of the caller's environment besides the ERC20_ANY_ variables.
KEEP = ("RUN_SHA256", "LEAN_NUM_THREADS")
NO_CAPS = [
    SYSTEM["setpriv"],
    "--bounding-set=-all",
    "--inh-caps=-all",
    "--ambient-caps=-all",
    "--no-new-privs",
    "--",
]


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
    gen = "--gen" in head
    if gen:
        head.remove("--gen")
    keys = ["seal", "seal-sha", "toolchain", "certify", "certify-sha", "out"]
    paths = ["seal", "toolchain", "certify", "out"]
    if gen:
        keys += ["solar", "solar-sha", "flat", "flat-sha"]
        paths += ["solar", "flat"]
    a = {k: opt(head, f"--{k}") for k in keys}
    for k in paths:
        a[k] = os.path.realpath(a[k])
    a["gen"] = gen
    return a, cmd


def root_owned(path):
    """Whether only root can rename PATH's entries: owned by root, writable by nobody else."""
    st = os.stat(path)
    return st.st_uid == 0 and not st.st_mode & 0o022


def system_owned(path):
    """Whether PATH resolves to a regular file that only root can change or rename: it and every
    directory above it root's, writable by nobody else."""
    real = os.path.realpath(path)
    if not os.path.isfile(real):
        return False
    parts = pathlib.PurePath(real).parents
    return all(root_owned(x) for x in (real, *map(str, parts)))


def kept(environ, **extra):
    """What a session's process keeps of ENVIRON: the ERC20_ANY_ variables and KEEP, then EXTRA."""
    e = {k: v for k, v in environ.items() if k.startswith("ERC20_ANY_") or k in KEEP}
    e.update(extra)
    return e


def system_digests():
    return {n: head_digest(p) for n, p in sorted(SYSTEM.items())}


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
    for k in ("seal", "toolchain", "certify", "out", "solar", "flat"):
        if k not in a:
            continue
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
    for p in SYSTEM.values():
        if not system_owned(p):
            fail(
                f"{p} is not a program of root's alone (the session runs it by that path)"
            )
    r = subprocess.run(
        [
            SYSTEM["unshare"],
            "--user",
            "--map-root-user",
            "--mount",
            "--propagation",
            "private",
            "--",
            SYSTEM["python3"],
            "-I",
            str(HERE / "confine.py"),
            "--inside",
            *sys.argv[1:],
        ],
        env=kept(os.environ, PATH=PATH),
        check=False,
    )
    sys.exit(r.returncode)


def mount(*args):
    r = subprocess.run(
        [SYSTEM["mount"], *args], capture_output=True, text=True, check=False
    )
    if r.returncode != 0:
        fail(f"mount {' '.join(args)}: {r.stderr.strip()}")


def tmpfs(path, name):
    """A new tmpfs at PATH, a directory made for it."""
    os.mkdir(path, 0o700)
    mount("-t", "tmpfs", "-o", "mode=0700,nosuid,nodev", name, path)


def read_only(path):
    return bool(os.statvfs(path).f_flag & os.ST_RDONLY)


def tree(root):
    """Every directory, regular file and symlink under ROOT (relative), refusing anything else
    and a symlink that is absolute or does not resolve to a regular file under ROOT
    (toolchain_digest.sh lists regular files alone)."""
    dirs, files, links = [], [], []
    for d, ds, fs in os.walk(root):
        for n in ds + fs:
            p = os.path.join(d, n)
            rel = os.path.relpath(p, root)
            m = os.lstat(p).st_mode
            if stat.S_ISLNK(m):
                to = os.path.realpath(p)
                if (
                    os.path.isabs(os.readlink(p))
                    or not to.startswith(root + "/")
                    or not os.path.isfile(to)
                ):
                    fail(f"{p} links outside {root} or to no regular file")
                links.append(rel)
            elif stat.S_ISDIR(m):
                dirs.append(rel)
            elif stat.S_ISREG(m):
                files.append(rel)
            else:
                fail(f"{p} is not a regular file or directory")
    return sorted(dirs), sorted(files, key=os.fsencode), sorted(links)


def copy_in(src, dst):
    """Copies SRC to DST, a new file of the session's tmpfs, and returns the SHA-256 of the bytes
    it wrote. DST keeps SRC's execute bits, read-only."""
    h = hashlib.sha256()
    fd = os.open(src, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
    with (
        os.fdopen(fd, "rb") as r,
        os.fdopen(os.open(dst, flags, 0o600), "wb") as w,
    ):
        x = os.fstat(r.fileno()).st_mode & 0o100
        for chunk in iter(lambda: r.read(1 << 20), b""):
            h.update(chunk)
            w.write(chunk)
    os.chmod(dst, 0o500 if x else 0o400)
    return h.hexdigest()


def head_digest(path, size=None):
    """The SHA-256 of PATH's first SIZE bytes, or of all of them."""
    with open(path, "rb") as f:
        return hashlib.sha256(f.read(size)).hexdigest()


def seal_dirs(root):
    """Makes every directory under ROOT, and ROOT, read-only (0500)."""
    for d, _, _ in os.walk(root, topdown=False):
        os.chmod(d, 0o500)


def copy_snapshot(s, dst):
    """Copies the sealed files from the snapshot into DST, each checked against the seal."""
    snap = s["snapshot"]
    for rel in sorted(s["dirs"], key=lambda r: r.count("/")):
        if rel != ".":
            os.makedirs(os.path.join(dst, rel), 0o700, exist_ok=True)
    for rel, want in sorted(s["files"].items()):
        os.makedirs(os.path.dirname(os.path.join(dst, rel)), 0o700, exist_ok=True)
        try:
            got = copy_in(os.path.join(snap, rel), os.path.join(dst, rel))
        except OSError as e:
            fail(f"the snapshot's {rel} cannot be copied: {e}")
        if got != want:
            fail(f"the snapshot's {rel} is not the sealed one")
    seal_dirs(dst)


def tc_copied(rel):
    """Whether the session copies the toolchain's file REL: bin and lib/lean, without the static
    libraries, which only a link needs."""
    return rel.startswith("bin/") or (
        rel.startswith("lib/lean/") and not rel.endswith(".a")
    )


def copy_tree(src, dst, copied):
    """Copies the files of SRC that COPIED(rel) selects, and every symlink, into DST, and returns
    the toolchain_digest.sh-style list of every file of SRC: each copied file with the digest of
    its copy, each other one with the digest of the original."""
    dirs, files, links = tree(src)
    for rel in dirs:
        os.makedirs(os.path.join(dst, rel), 0o700, exist_ok=True)
    rows = []
    for rel in files:
        p = os.path.join(src, rel)
        try:
            d = copy_in(p, os.path.join(dst, rel)) if copied(rel) else plan.digest(p)
        except OSError as e:
            fail(f"{p} cannot be copied: {e}")
        rows.append(f"{d}  ./{rel}\n")
    for rel in links:
        os.symlink(os.readlink(os.path.join(src, rel)), os.path.join(dst, rel))
    seal_dirs(dst)
    return "".join(rows), sum(1 for rel in files if copied(rel))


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


def generate(a, runner, solar, flat):
    """Runs the generation with the session's root read-only and a fresh tmpfs at ROOT/gen its
    only writable place: solar on the session's copy of the flattened port, given on its standard
    input, then gen.py --check on that copy, each in a new PID namespace whose processes all die
    with it, with no variable of the caller's. Returns its output directory, which must hold
    exactly GEN_OUT."""
    lean = os.environ.get("ERC20_ANY_LEAN", "")
    if not os.path.isabs(lean) or not os.path.isdir(lean):
        fail("ERC20_ANY_LEAN must be the absolute path of the solidity-lean checkout")
    g = f"{ROOT}/gen"
    tmpfs(g, "erc20_any_gen")
    out, tmp = f"{g}/out", f"{g}/tmp"
    for d in (out, tmp):
        os.mkdir(d, 0o700)
    gen_py = f"{runner}/erc20_any/gen.py"
    py = [SYSTEM["python3"], "-I"]
    env = {"PATH": PATH, "LANG": "C.UTF-8"}
    r = subprocess.run(
        [*py, gen_py, "--options"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    opts = r.stdout.split()
    if r.returncode != 0 or not opts:
        fail("gen.py --options printed no options")
    # The bytes solar compiles, read once from the session's read-only copy: their digest is the
    # one the session checks and records, and solar reads exactly them, on its standard input.
    data = pathlib.Path(flat).read_bytes()
    if hashlib.sha256(data).hexdigest() != a["flat-sha"]:
        fail("the session's copy of the flattened port changed")
    jail = [SYSTEM["unshare"], "--pid", "--fork", "--kill-child", "--", *NO_CAPS]
    mount("-o", "remount,bind,ro,nosuid,nodev", COVER)
    with open(f"{out}/fresh.json", "xb") as fresh:
        emit = [solar, *opts, "--emit", "bin-runtime", "-"]
        rc = subprocess.run(
            [*jail, *emit], input=data, stdout=fresh, cwd=tmp, env=env, check=False
        ).returncode
    if rc == 0:
        check = [SYSTEM["time"], "-v", "-o", f"{out}/gen_check.time", *py, gen_py]
        check += [lean, f"{out}/fresh.json", plan.NAME, "--flat", flat, "--check"]
        check += ["--statement-out", f"{out}/Statement.lean"]
        genv = dict(env, FLAT_SHA256=a["flat-sha"], TMPDIR=tmp, HOME=tmp)
        with open(f"{out}/gen_check.log", "xb") as log:
            rc = subprocess.run(
                [*jail, *check],
                stdout=log,
                stderr=subprocess.STDOUT,
                cwd=lean,
                env=genv,
                check=False,
            ).returncode
        with open(f"{out}/steps", "a") as steps:
            steps.write(f"gen_check exit={rc} peak_rss_kb={peak_rss(out)} {now()}\n")
        what = "the generation step"
    else:
        what = "solar"
    mount("-o", "remount,bind,rw,nosuid,nodev", COVER)
    if head_digest(flat) != a["flat-sha"]:
        fail("the session's copy of the flattened port changed")
    if rc != 0:
        if os.path.isfile(f"{out}/gen_check.log"):
            sys.stderr.write(
                pathlib.Path(out, "gen_check.log").read_text(errors="replace")
            )
        fail(f"{what} exited {rc}")
    got = sorted(os.listdir(out))
    if got != sorted(GEN_OUT):
        fail(f"the generation step wrote {got}, not {sorted(GEN_OUT)}")
    for n in got:
        if not stat.S_ISREG(os.lstat(f"{out}/{n}").st_mode):
            fail(f"the generation step's {n} is not a regular file")
    return out


def peak_rss(out):
    """The peak RSS GNU time recorded for the generation check, in KiB."""
    try:
        t = pathlib.Path(out, "gen_check.time").read_text()
    except OSError:
        return ""
    m = re.search(r"Maximum resident set size \(kbytes\): (\d+)", t)
    return m[1] if m else ""


def now():
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def inside(a, cmd):
    # The session's python is the one outside() checked, by its path, whatever ran outside().
    exe = os.path.realpath("/proc/self/exe")
    if exe != os.path.realpath(SYSTEM["python3"]):
        fail(f"the session runs {exe}, not {SYSTEM['python3']}")
    parent_fd = os.open(os.path.dirname(a["out"]), os.O_RDONLY | os.O_DIRECTORY)
    seal_body = pathlib.Path(a["seal"]).read_bytes()
    if hashlib.sha256(seal_body).hexdigest() != a["seal-sha"]:
        fail(f"{a['seal']} is not the seal with SHA-256 {a['seal-sha']}")
    s = json.loads(seal_body)
    if s.get("schema") != plan.SEAL_SCHEMA:
        fail(f"{a['seal']} is not an {plan.SEAL_SCHEMA} seal")
    mount("-t", "tmpfs", "-o", "mode=0700,nosuid,nodev", "erc20_any", COVER)
    sealed, tc, bindir, runner = (
        f"{ROOT}/sealed",
        f"{ROOT}/tc",
        f"{ROOT}/bin",
        f"{ROOT}/runner",
    )
    cert = f"{bindir}/certify"
    work, tmp = f"{ROOT}/work", f"{ROOT}/tmp"
    os.mkdir(ROOT, 0o700)
    for d in (sealed, tc, bindir, runner):
        tmpfs(d, "erc20_any_" + os.path.basename(d))
    run_list, run_n = copy_tree(str(HERE.parent), runner, lambda rel: True)
    copy_snapshot(s, sealed)
    if bad := plan.seal_problems(s, sealed):
        fail(f"the snapshot is not the sealed one ({len(bad)}): " + "; ".join(bad[:10]))
    tc_list, tc_n = copy_tree(a["toolchain"], tc, tc_copied)
    record = pathlib.Path(runner, "toolchain.sha256").read_text().strip()
    tc_sha = hashlib.sha256(tc_list.encode()).hexdigest()
    if tc_sha != record:
        fail(f"the toolchain {a['toolchain']} is not the one toolchain.sha256 records")
    if copy_in(a["certify"], cert) != a["certify-sha"]:
        fail(f"the certify executable is not the one with SHA-256 {a['certify-sha']}")
    mounts = [sealed, tc, bindir, runner]
    src, solar, flat = (
        f"{ROOT}/src",
        f"{bindir}/solar",
        f"{ROOT}/src/UniswapV2ERC20.sol",
    )
    if a["gen"]:
        # The compiler and the one source it compiles, frozen: the generation step reads these
        # copies alone.
        if copy_in(a["solar"], solar) != a["solar-sha"]:
            fail(f"the solar executable is not the one with SHA-256 {a['solar-sha']}")
        tmpfs(src, "erc20_any_src")
        if copy_in(a["flat"], flat) != a["flat-sha"]:
            fail(f"the flattened port is not the one with SHA-256 {a['flat-sha']}")
        os.chmod(src, 0o500)
        mounts.append(src)
    os.chmod(bindir, 0o500)
    for d in mounts:
        mount("-o", "remount,bind,ro,nosuid,nodev", d)
    if a["gen"] and (
        head_digest(solar) != a["solar-sha"] or head_digest(flat) != a["flat-sha"]
    ):
        fail("the session's copies of solar and the flattened port changed")
    system = system_digests()
    env = kept(
        os.environ,
        PATH=PATH,
        LANG="C.UTF-8",
        HOME=tmp,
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
    gen_out = generate(a, runner, solar, flat) if a["gen"] else None
    for d in (work, tmp):
        os.mkdir(d, 0o700)
    gen_sha, gen_steps = {}, 0
    if gen_out:
        gen_sha = {n: copy_in(f"{gen_out}/{n}", f"{work}/{n}") for n in GEN_OUT}
        gen_steps = os.path.getsize(f"{work}/steps")
        # The command's steps append to the generation step's.
        os.chmod(f"{work}/steps", 0o600)
        r = subprocess.run(
            [SYSTEM["umount"], os.path.dirname(gen_out)],
            capture_output=True,
            check=False,
        )
        if r.returncode != 0:
            fail(f"cannot unmount the generation step's tmpfs: {r.stderr.strip()}")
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
        "system": {n: {"path": SYSTEM[n], "sha256": d} for n, d in system.items()},
        "python": exe,
        "copies": {
            "sealed": len(s["files"]),
            "toolchain": tc_n,
            "runner": run_n,
        },
    }
    if a["gen"]:
        session["gen"] = gen_sha
        session["solar"] = a["solar"]
        session["solar_sha256"] = a["solar-sha"]
        session["flat"] = a["flat"]
        session["flat_sha256"] = a["flat-sha"]
    pathlib.Path(work, "confine.json").write_text(
        json.dumps(session, indent=1, sort_keys=True) + "\n"
    )
    if cmd[0] == "bash":
        cmd = [SYSTEM["bash"], "--noprofile", "--norc", *cmd[1:]]
    rc = subprocess.run([*NO_CAPS, *cmd], env=env, check=False).returncode
    bad = [f"the command exited {rc}"] if rc != 0 else []
    bad += [
        f"{SYSTEM[n]} changed during the session"
        for n, d in system_digests().items()
        if d != system[n]
    ]
    bad += [f"{d} is no longer read-only" for d in mounts if not read_only(d)]
    bad += [f"snapshot: {x}" for x in plan.seal_problems(s, sealed)]
    bad += [
        f"the generation step's {n} changed"
        for n, d in gen_sha.items()
        if not os.path.isfile(f"{work}/{n}")
        or head_digest(f"{work}/{n}", gen_steps if n == "steps" else None) != d
    ]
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
    extra = ", solar and the flattened port" if a["gen"] else ""
    print(
        f"confine: {len(s['files'])} sealed files, {tc_n} toolchain files, {run_n} runner files, "
        f"the certify executable{extra} copied and checked; {len(names)} files to {a['out']}",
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
