#!/usr/bin/env python3
"""The run manifest of an erc20_any run: the resolved artifacts check-final accepted, which the
kernel replay and the negatives consume instead of the checkout.

    plan.py seal OUT --closure LISTING --toolchain DIR
    plan.py sealed SEAL_JSON SHA256
    plan.py bind FRESH_JSON STATEMENT_LEAN
    plan.py write LEAN_DIR OUT --fresh FRESH_JSON --check-final CHECK_JSON --certify BIN
                  --solar BIN --toolchain DIR --seal SEAL_JSON --seal-sha SHA256
                  --bind BIND_LEAN --bind-log LOG --bind-time TIME
                  --gen-check LOG --gen-check-time TIME
    plan.py verify RUN_JSON SHA256
    plan.py field RUN_JSON SHA256 KEY
    plan.py closure RUN_JSON SHA256 CLOSURE_JSON
    plan.py receipt RUN_JSON SHA256 RECEIPT_JSON
    plan.py digest RUN_JSON SHA256 PATH

seal copies the import closure of the final module, as a module listing (certify check-final
--closure, run after the build) resolved it, into OUT/snapshot: each module's .olean with its
.olean.private, .olean.server, .ilean, .ir and .ir.sig (those that exist; the absent ones are
recorded), the toolchain's modules under OUT/snapshot/sys/lib/lean and every other module under
OUT/snapshot/lib, each at its module path. The snapshot is the runner's own: its directories are
created 0700 and each file is a new inode created exclusively and read-only (0400), so no
descriptor but the copying one ever writes it, whatever descriptors are open on the build's
files; each copy is hashed as it is written. The directories are then made 0500, and after a
settle past one tick of the file-time clock each file's and directory's stamp (inode, mode,
links, size, mtime and ctime) is recorded with its bytes checked again: a later write, through
any descriptor, a chmod, a rename or a new link changes a ctime, which no unprivileged process
can set back, even when the bytes are restored. seal writes OUT/seal.json, read-only and never
replaced, with each module's olean in the snapshot, each file's SHA-256 and every stamp, and
prints its SHA-256 (also OUT/seal.json.sha256). It refuses an OUT that already holds a snapshot.
Every later step (check-final, the binding, the closure listing, the kernel replay and the
negative cases) imports from the snapshot alone, with LEAN_PATH set to OUT/snapshot/lib and
OUT/snapshot/sys/lib/lean and LEAN_SYSROOT to OUT/snapshot/sys (sealed.sh), so they read the same
modules whatever the checkout's .lake holds. sealed refuses unless the snapshot is exactly the
sealed files and directories: none extra or missing, none changed, none with another stamp, no
symlink and nothing writable.

bind prints the Lean source that binds the checked theorem to the fresh emit, run on the
snapshot after check-final: STATEMENT_LEAN, the checkout's statement module (gen.py --check
accepts it as this run's generation first), must have the claim's shape (one runtimeBytes, the
fresh emit's runtime bytes, and a Statement whose last conjunct is Expected src specAny
runtimeBytes and Expected src specScoped runtimeBytes and which binds the stage export's bytecode
to runtimeBytes); the source elaborates that text again in Certified.erc20_any.Bind, beside the
checked modules, then checks that runtimeBytes is the fresh emit's runtime bytes (decide
+kernel), that every constant Bind.Statement reaches in Bind is the checked Final constant of the
same name with the same kind, type and value, and that the checked Final.final is a theorem
whose type is Final.Statement. A checked statement that is not the text's, such as one whose
claim does not mention runtimeBytes, fails.

write records, after a passing check-final, OUT/run.json: the checkout and its HEAD, the replay's
module, theorem and statement, the fresh emit and its runtime bytes, check-final's result, the
certify and solar executables, the toolchain and the SHA-256 of its file list (as
toolchain_digest.sh computes it), the seal, the binding and the generation check, the digest of
every input file of the generation (the generated modules, the proof, the flattened port and its
imported AST, the stage export and its options, the lakefile and lake manifest), and every module
of the final theorem's closure. It refuses unless the seal holds, check-final read every module
from the snapshot and no other, gen.py --check accepted the generation, and the binding is the
fresh emit's and the checkout statement's and passed (exit 0, nothing printed). It writes the
manifest read-only, never replacing one, and prints its SHA-256 (also OUT/run.json.sha256).

verify refuses unless RUN_JSON has SHA256, every recorded file still has its digest, the seal
holds (bytes and stamps) and the toolchain still has its file list. field prints one value (a dotted KEY) of the
manifest with SHA256. closure refuses unless a module listing (check-final --closure) resolves
exactly the manifest's modules to the same snapshot oleans. receipt refuses unless a replay
receipt (certify replay --receipt) replayed the manifest's theorem and statement with the
manifest's certify executable and toolchain, every constant of the closure accounted for and no
sorry. digest prints the recorded SHA-256 of an input file (PATH relative to the checkout).
"""

import hashlib
import json
import os
import pathlib
import re
import stat
import subprocess
import sys
import time

NAME = "erc20_any"
SCHEMA = "erc20_any-run/3"
SEAL_SCHEMA = "erc20_any-seal/2"
FINAL_NS = f"Certified.{NAME}.Final"
BIND_NS = f"Certified.{NAME}.Bind"
# The statement's claim and its bytes conjunct, as gen.py writes them: the byte argument of both
# Expected conjuncts is runtimeBytes, which the stage export's bytecode equals.
CLAIM = "  Expected src specAny runtimeBytes ∧ Expected src specScoped runtimeBytes"
BYTES_CONJUNCT = "  SolarTV.Export.UniswapV2ERC20.bytecode = runtimeBytes ∧"
# Past one tick of the coarsest file-time clock: a write after the seal's stamps changes a ctime.
SETTLE = 0.1
EXTS = (".olean", ".olean.private", ".olean.server", ".ilean", ".ir", ".ir.sig")
INPUTS = (
    "lakefile.lean",
    "lake-manifest.json",
    "Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean",
    "Contracts/UniswapV2/ERC20/Source.lean",
    "scripts/verify/uniswap-v2/UniswapV2ERC20.sol",
    "Certified/uv2_erc20/options",
    "Certified/uv2_erc20/gen/UniswapV2ERC20/manifest.json",
    "Certified/uv2_erc20/gen/UniswapV2ERC20/Manifest.lean",
)


def fail(msg):
    print(f"plan: error: {msg}", file=sys.stderr)
    sys.exit(1)


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def real(path):
    return os.path.realpath(path)


def opt(args, flag):
    if flag not in args or args.index(flag) + 1 >= len(args):
        fail(f"plan.py needs {flag}")
    return args[args.index(flag) + 1]


def runtime_of(fresh):
    hexs = [
        v["bin-runtime"]
        for k, v in json.loads(pathlib.Path(fresh).read_text())["contracts"].items()
        if k.endswith(":UniswapV2ERC20")
    ]
    if len(hexs) != 1:
        fail("the fresh emit has no single UniswapV2ERC20")
    return bytes.fromhex(hexs[0])


def read_json(path, what):
    try:
        return json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError) as e:
        fail(f"{what} {path} is not JSON: {e}")


def modules_of(r, path):
    """A listing's modules, module -> resolved olean."""
    rows = r.get("modules")
    if not isinstance(rows, list) or not rows:
        fail(f"{path} lists no modules")
    mods = {}
    for row in rows:
        m, p = row.get("module"), row.get("path")
        if not isinstance(m, str) or not isinstance(p, str) or m in mods:
            fail(f"{path}: bad or repeated module row {row!r}")
        mods[m] = real(p)
    return mods


def write_once(path, body, what):
    """Writes BODY to PATH read-only, never over an existing file, and its SHA-256 beside it."""
    side = path.parent / (path.name + ".sha256")
    if path.exists() or side.exists():
        fail(f"{path} exists: {what} is never replaced")
    tmp = path.parent / f".{path.name}.{os.getpid()}"
    with open(tmp, "xb") as f:
        f.write(body)
        f.flush()
        os.fsync(f.fileno())
    os.chmod(tmp, 0o444)
    try:
        os.link(tmp, path)
    except FileExistsError:
        fail(f"{path} exists: {what} is never replaced")
    finally:
        os.unlink(tmp)
    sha = hashlib.sha256(body).hexdigest()
    with open(side, "x") as f:
        f.write(f"{sha}  {path.name}\n")
    os.chmod(side, 0o444)
    return sha


def toolchain_list_sha(tc):
    """The SHA-256 of the toolchain's file list, as toolchain_digest.sh computes it."""
    rows = []
    for d, dirs, files in os.walk(tc):
        for n in files:
            p = os.path.join(d, n)
            if stat.S_ISREG(os.lstat(p).st_mode):
                rows.append("./" + os.path.relpath(p, tc))
    rows.sort(key=os.fsencode)
    body = "".join(f"{digest(os.path.join(tc, r))}  {r}\n" for r in rows)
    return hashlib.sha256(body.encode()).hexdigest()


def stamp(path):
    """What any write to PATH changes, through whatever descriptor, and what no unprivileged
    process can set back: the inode, mode, links, size, mtime and ctime."""
    st = os.lstat(path)
    return [
        st.st_dev,
        st.st_ino,
        st.st_mode,
        st.st_nlink,
        st.st_size,
        st.st_mtime_ns,
        st.st_ctime_ns,
    ]


def copy_private(src, dst):
    """Copies SRC to DST, created exclusively and read-only (0400), so no descriptor but this
    one ever writes it, and returns the SHA-256 of the bytes it wrote."""
    h = hashlib.sha256()
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
    with os.fdopen(os.open(dst, flags, 0o400), "wb") as w, open(src, "rb") as r:
        for chunk in iter(lambda: r.read(1 << 20), b""):
            h.update(chunk)
            w.write(chunk)
    return h.hexdigest()


def seal(args):
    if len(args) != 5:
        fail("usage: plan.py seal OUT --closure LISTING --toolchain DIR")
    out = pathlib.Path(real(args[0]))
    snap = out / "snapshot"
    if snap.exists() or (out / "seal.json").exists():
        fail(f"{out} already holds a sealed snapshot: a snapshot is never replaced")
    listing = opt(args, "--closure")
    r = read_json(listing, "the module listing")
    if r.get("ok") is not True:
        fail(f"{listing} is not a module listing")
    mods = modules_of(r, listing)
    tclib = os.path.join(real(opt(args, "--toolchain")), "lib", "lean") + os.sep
    for m, p in mods.items():
        if not p.endswith("/" + m.replace(".", "/") + ".olean"):
            fail(f"the olean of {m} ({p}) is not at its module path")
    os.mkdir(snap, 0o700)
    rows, files, absent = {}, {}, []
    for m, p in sorted(mods.items()):
        rel = m.replace(".", "/")
        root = "sys/lib/lean" if p.startswith(tclib) else "lib"
        base = p[: -len(".olean")]
        for ext in EXTS:
            key = f"{root}/{rel}{ext}"
            if not os.path.isfile(base + ext):
                absent.append(key)
                continue
            d = snap
            for part in pathlib.PurePath(key).parent.parts:
                d = d / part
                if not d.is_dir():
                    os.mkdir(d, 0o700)
            files[key] = copy_private(base + ext, snap / key)
        if f"{root}/{rel}.olean" not in files:
            fail(f"the olean of {m} ({p}) is missing")
        rows[m] = str(snap / f"{root}/{rel}.olean")
    for d, _, _ in os.walk(snap, topdown=False):
        os.chmod(d, 0o500)
    # Each copy was hashed as it was written; after the settle its stamp pins those bytes: a
    # later write through any descriptor, even one opened before the seal, changes its ctime.
    time.sleep(SETTLE)
    stamps = {}
    for key, want in files.items():
        p = snap / key
        before = stamp(p)
        if digest(p) != want or stamp(p) != before or before[2] & 0o7777 != 0o400:
            fail(f"{key} changed while it was sealed")
        stamps[key] = before
    dirs = {os.path.relpath(d, snap): stamp(d) for d, _, _ in os.walk(snap)}
    body = {
        "schema": SEAL_SCHEMA,
        "snapshot": str(snap),
        "lib": str(snap / "lib"),
        "sys": str(snap / "sys"),
        "toolchain": tclib[: -len("/lib/lean/")],
        "modules": rows,
        "files": files,
        "stamps": stamps,
        "dirs": dirs,
        "absent": absent,
    }
    data = (json.dumps(body, indent=1, sort_keys=True) + "\n").encode()
    print(write_once(out / "seal.json", data, "a seal"))


def load(path, sha, schema=SCHEMA, what="run manifest"):
    if not re.fullmatch(r"[0-9a-f]{64}", sha or ""):
        fail(f"the {what}'s SHA-256 must be given")
    try:
        body = pathlib.Path(path).read_bytes()
    except OSError as e:
        fail(f"cannot read the {what}: {e}")
    if hashlib.sha256(body).hexdigest() != sha:
        fail(f"{path} is not the {what} with SHA-256 {sha}")
    doc = json.loads(body)
    if doc.get("schema") != schema:
        fail(f"{path} is not an {schema} {what}")
    return doc


def seal_problems(s):
    """Why the snapshot is not exactly the sealed files, or []."""
    snap = s["snapshot"]
    st = os.lstat(snap) if os.path.lexists(snap) else None
    if st is None or not stat.S_ISDIR(st.st_mode):
        return [f"{snap} is not a directory"]
    bad = [f"{snap} is writable"] if st.st_mode & 0o222 else []
    if stamp(snap) != s["dirs"].get("."):
        bad.append(f"{snap} was modified after the seal")
    seen, seen_dirs = set(), {"."}
    for d, dirs, fs in os.walk(snap):
        for n in dirs + fs:
            p = os.path.join(d, n)
            rel = os.path.relpath(p, snap)
            st = os.lstat(p)
            if stat.S_ISLNK(st.st_mode):
                bad.append(f"{rel} is a symlink")
                continue
            if st.st_mode & 0o222:
                bad.append(f"{rel} is writable")
            if stat.S_ISDIR(st.st_mode):
                seen_dirs.add(rel)
                if rel not in s["dirs"]:
                    bad.append(f"{rel}/ is not sealed")
                elif stamp(p) != s["dirs"][rel]:
                    bad.append(f"{rel}/ was modified after the seal")
                continue
            if not stat.S_ISREG(st.st_mode):
                bad.append(f"{rel} is not a regular file")
                continue
            seen.add(rel)
            want = s["files"].get(rel)
            if want is None:
                bad.append(f"{rel} is not sealed")
            elif digest(p) != want:
                bad.append(f"{rel} changed")
            if want is not None and stamp(p) != s["stamps"].get(rel):
                bad.append(f"{rel} was modified after the seal")
    bad += [f"{rel} is missing" for rel in s["files"] if rel not in seen]
    bad += [f"{rel}/ is missing" for rel in s["dirs"] if rel not in seen_dirs]
    for m, p in s["modules"].items():
        if os.path.relpath(p, snap) not in s["files"]:
            bad.append(f"the olean of {m} is not in the snapshot")
    return bad


def load_seal(path, sha):
    s = load(path, sha, SEAL_SCHEMA, "seal")
    if bad := seal_problems(s):
        fail(f"the snapshot is not the sealed one ({len(bad)}): " + "; ".join(bad[:10]))
    return s


def sealed(args):
    if len(args) != 2:
        fail("usage: plan.py sealed SEAL_JSON SHA256")
    s = load_seal(*args)
    print(f"sealed: {len(s['files'])} files of {len(s['modules'])} modules")


# The comparison, in the checked environment, of the snapshot's statement with the statement
# module's text elaborated again in BIND_NS: from BIND_NS.Statement, every constant of BIND_NS it
# reaches must be the FINAL_NS constant of the same name, of the same kind, universe parameters,
# type and value (with BIND_NS read as FINAL_NS), none may name FINAL_NS itself, and the checked
# theorem FINAL_NS.final must be a theorem whose type is the constant FINAL_NS.Statement.
CHECK = """open Lean Elab Command in
run_cmd do
  let env ← getEnv
  let b := "@B@".toName
  let f := "@F@".toName
  let ren : Expr → Expr := fun e => e.replace fun
    | .const n us => if b.isPrefixOf n then some (.const (n.replacePrefix b f) us) else none
    | _ => none
  let kind : ConstantInfo → String := fun
    | .defnInfo d => match d.safety with
      | .safe => "def" | .unsafe => "unsafe def" | .partial => "partial def"
    | .thmInfo _ => "theorem" | .axiomInfo _ => "axiom" | .opaqueInfo _ => "opaque"
    | .quotInfo _ => "quot" | .inductInfo _ => "inductive" | .ctorInfo _ => "constructor"
    | .recInfo _ => "recursor"
  let mut todo := #[b ++ "Statement".toName]
  let mut seen : NameSet := {}
  while !todo.isEmpty do
    let n := todo.back!
    todo := todo.pop
    if seen.contains n then continue
    seen := seen.insert n
    let some bc := env.find? n | throwError "bind: {n} is not defined"
    let m := n.replacePrefix b f
    let some fc := env.find? m | throwError "bind: the checked environment has no {m}"
    let bv := bc.value? (allowOpaque := true)
    unless kind fc == kind bc && fc.levelParams == bc.levelParams && fc.type == ren bc.type &&
        fc.value? (allowOpaque := true) == bv.map ren do
      throwError "bind: the checked {m} is not the statement module's"
    for c in bc.type.getUsedConstants ++ (bv.map (·.getUsedConstants)).getD #[] do
      if f.isPrefixOf c then throwError "bind: {n} names {c}"
      if b.isPrefixOf c then todo := todo.push c
  let fin := f ++ "final".toName
  let some fi := env.find? fin | throwError "bind: the checked environment has no {fin}"
  unless (fi matches .thmInfo _) && fi.type == .const (f ++ "Statement".toName) [] do
    throwError "bind: {fin} is not a theorem whose type is {f}.Statement"
"""


def statement_parts(text, runtime):
    """The statement module's imports and body, refused unless it has the claim's shape: one
    FINAL_NS namespace and no other mention of Final, one runtimeBytes that is RUNTIME, and one
    Statement whose last conjunct is CLAIM and which holds BYTES_CONJUNCT."""
    lines = text.split("\n")
    n = 0
    while n < len(lines) and lines[n].startswith("import "):
        n += 1
    imports, body = lines[:n], lines[n:]
    if (
        not imports
        or body.count(f"namespace {FINAL_NS}") != 1
        or body.count(f"end {FINAL_NS}") != 1
        or text.count("Final") != 2
    ):
        fail(f"the statement module is not one {FINAL_NS} namespace")
    rb = re.findall(
        r"^def runtimeBytes : List Nat :=\s*\[([0-9,\s]*)\]$", text, re.MULTILINE
    )
    if len(rb) != 1 or len(re.findall(r"^def runtimeBytes\b", text, re.MULTILINE)) != 1:
        fail("the statement module has no single runtimeBytes list")
    if [int(x) for x in rb[0].replace(",", " ").split()] != list(runtime):
        fail("the statement's runtimeBytes are not the fresh emit's runtime bytes")
    st = re.findall(r"^def Statement : Prop :=\n((?:  .*\n)+)", text, re.MULTILINE)
    if len(st) != 1 or len(re.findall(r"^def Statement\b", text, re.MULTILINE)) != 1:
        fail("the statement module has no single Statement")
    block = st[0].rstrip("\n").split("\n")
    if block[-1] != CLAIM or BYTES_CONJUNCT not in block:
        fail(
            "the Statement does not claim Expected of runtimeBytes, the stage export's bytecode"
        )
    return imports, body


def bind_source(runtime, statement):
    """The binding of the checked statement to the fresh emit, in the snapshot's environment:
    runtimeBytes is the fresh emit's runtime bytes (decide +kernel), and the checked statement and
    every constant it reaches are the statement module's own (STATEMENT, elaborated again in
    BIND_NS)."""
    imports, body = statement_parts(statement, runtime)
    again = (
        "\n".join(body)
        .replace(f"namespace {FINAL_NS}", f"namespace {BIND_NS}")
        .replace(f"end {FINAL_NS}", f"end {BIND_NS}")
        .strip("\n")
    )
    nums = [str(b) for b in runtime]
    rows = [", ".join(nums[i : i + 24]) for i in range(0, len(nums), 24)]
    return (
        "\n".join(imports)
        + f"\nimport {NAME}.Final\nimport Lean.Elab.Command\n\n"
        + "-- Written by plan.py bind: the statement module's text, elaborated again in\n"
        + f"-- {BIND_NS}, then the checks of the checked environment against it.\n\n"
        + again
        + "\n\nset_option maxRecDepth 100000 in\n"
        + f"example : {FINAL_NS}.runtimeBytes =\n"
        + "    ["
        + ",\n     ".join(rows)
        + "] := by\n"
        + "  decide +kernel\n\n"
        + CHECK.replace("@B@", BIND_NS).replace("@F@", FINAL_NS)
    )


def bind(args):
    if len(args) != 2:
        fail("usage: plan.py bind FRESH_JSON STATEMENT_LEAN")
    try:
        statement = pathlib.Path(args[1]).read_text()
    except OSError as e:
        fail(f"cannot read the statement module: {e}")
    sys.stdout.write(bind_source(runtime_of(args[0]), statement))


def passed(time_file):
    """Whether a GNU time file records exit 0."""
    return re.search(
        r"^\s*Exit status: 0$", pathlib.Path(time_file).read_text(), re.MULTILINE
    )


def write(args):
    if len(args) < 2:
        fail("usage: plan.py write LEAN_DIR OUT --fresh ... (see the module docs)")
    lean, out = pathlib.Path(real(args[0])), pathlib.Path(real(args[1]))
    run_json = out / "run.json"
    if run_json.exists() or (out / "run.json.sha256").exists():
        fail(f"{run_json} exists: a run manifest is never replaced")
    fresh, check = real(opt(args, "--fresh")), real(opt(args, "--check-final"))
    head = subprocess.run(
        ["git", "-C", str(lean), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    if head.returncode != 0 or not re.fullmatch(r"[0-9a-f]{40}", head.stdout.strip()):
        fail(f"{lean} has no git HEAD")
    r = read_json(check, "check-final's result")
    if r.get("ok") is not True or r.get("command") != "check-final":
        fail(f"{check} is not a passing check-final result")
    mods = modules_of(r, check)
    final_mod = f"{NAME}.Final"
    if final_mod not in mods or f"{NAME}.Statement" not in mods:
        fail(f"check-final's closure does not hold {final_mod} and {NAME}.Statement")
    seal_json, seal_sha = real(opt(args, "--seal")), opt(args, "--seal-sha")
    s = load_seal(seal_json, seal_sha)
    if mods != s["modules"]:
        diff = sorted(set(mods.items()) ^ set(s["modules"].items()))
        fail(
            f"check-final did not read the sealed snapshot ({len(diff)}): "
            + "; ".join(f"{m} at {p}" for m, p in diff[:10])
        )
    runtime = runtime_of(fresh)
    bind_lean = real(opt(args, "--bind"))
    bind_log, bind_time = real(opt(args, "--bind-log")), real(opt(args, "--bind-time"))
    gen_log, gen_time = (
        real(opt(args, "--gen-check")),
        real(opt(args, "--gen-check-time")),
    )
    statement = lean / "Certified" / NAME / "Statement.lean"
    try:
        gen_out = pathlib.Path(gen_log).read_text()
        m = re.fullmatch(r"checked \S+: (\d+) runtime bytes\n", gen_out)
        if not m or int(m[1]) != len(runtime) or not passed(gen_time):
            fail(f"gen.py --check did not accept the checkout's generation ({gen_log})")
        if pathlib.Path(bind_lean).read_text() != bind_source(
            runtime, statement.read_text()
        ):
            fail(
                f"{bind_lean} does not bind the fresh emit's bytes and the checkout's statement"
            )
        if pathlib.Path(bind_log).read_bytes():
            fail(f"the binding printed something ({bind_log})")
        if not passed(bind_time):
            fail(f"the binding did not pass ({bind_time})")
    except OSError as e:
        fail(f"the binding is incomplete: {e}")
    inputs = [str(lean / f) for f in INPUTS] + sorted(
        str(p) for p in (lean / "Certified" / NAME).glob("*.lean")
    )
    files = {}
    for f in inputs:
        if not os.path.isfile(f):
            fail(f"input {f} is missing")
        files[f] = digest(f)
    tools = {}
    for k in ("certify", "solar"):
        p = real(opt(args, f"--{k}"))
        tools[k] = {"path": p, "sha256": digest(p)}
    tc = real(opt(args, "--toolchain"))
    if tc != s["toolchain"]:
        fail(f"the seal's toolchain {s['toolchain']} is not {tc}")
    plan = {
        "schema": SCHEMA,
        "lean_dir": str(lean),
        "head": head.stdout.strip(),
        "replay": {
            "module": final_mod,
            "theorem": f"Certified.{NAME}.Final.final",
            "statement": f"Certified.{NAME}.Final.Statement",
        },
        "fresh": {
            "path": fresh,
            "sha256": digest(fresh),
            "runtime_sha256": hashlib.sha256(runtime).hexdigest(),
            "runtime_len": len(runtime),
        },
        "check_final": {
            "path": check,
            "sha256": digest(check),
            "message": r.get("message", ""),
        },
        "bind": {
            "path": bind_lean,
            "sha256": digest(bind_lean),
            "log": bind_log,
            "log_sha256": digest(bind_log),
            "time": bind_time,
            "time_sha256": digest(bind_time),
        },
        "gen_check": {
            "log": gen_log,
            "log_sha256": digest(gen_log),
            "time": gen_time,
            "time_sha256": digest(gen_time),
        },
        "seal": {
            "path": seal_json,
            "sha256": seal_sha,
            "snapshot": s["snapshot"],
            "lib": s["lib"],
            "sys": s["sys"],
        },
        "tools": tools,
        "toolchain": tc,
        "toolchain_list_sha256": toolchain_list_sha(tc),
        "files": files,
        "modules": mods,
    }
    body = (json.dumps(plan, indent=1, sort_keys=True) + "\n").encode()
    print(write_once(run_json, body, "a run manifest"))


def verify(args):
    if len(args) != 2:
        fail("usage: plan.py verify RUN_JSON SHA256")
    plan = load(*args)
    recorded = dict(plan["files"])
    for k in ("fresh", "check_final"):
        recorded[plan[k]["path"]] = plan[k]["sha256"]
    b, g = plan["bind"], plan["gen_check"]
    recorded[b["path"]] = b["sha256"]
    for x in (b, g):
        recorded[x["log"]] = x["log_sha256"]
        recorded[x["time"]] = x["time_sha256"]
    for t in plan["tools"].values():
        recorded[t["path"]] = t["sha256"]
    bad = []
    for p, want in sorted(recorded.items()):
        if not os.path.isfile(p):
            bad.append(f"{p} is missing")
        elif digest(p) != want:
            bad.append(f"{p} changed")
    s = load(plan["seal"]["path"], plan["seal"]["sha256"], SEAL_SCHEMA, "seal")
    bad += [f"snapshot: {x}" for x in seal_problems(s)]
    if s["modules"] != plan["modules"]:
        bad.append("the seal's modules are not the run's")
    if toolchain_list_sha(plan["toolchain"]) != plan["toolchain_list_sha256"]:
        bad.append(f"the toolchain {plan['toolchain']} changed")
    if bad:
        fail(f"the checkout is not the run's ({len(bad)}): " + "; ".join(bad[:10]))
    print(
        f"verified {len(recorded)} files and {len(s['files'])} sealed files of {args[0]} ({args[1]})"
    )


def field(args):
    if len(args) != 3:
        fail("usage: plan.py field RUN_JSON SHA256 KEY")
    v = load(args[0], args[1])
    for k in args[2].split("."):
        if not isinstance(v, dict) or k not in v:
            fail(f"{args[0]} has no {args[2]}")
        v = v[k]
    if not isinstance(v, (str, int)):
        fail(f"{args[2]} is not a scalar")
    print(v)


def closure(args):
    if len(args) != 3:
        fail("usage: plan.py closure RUN_JSON SHA256 CLOSURE_JSON")
    plan = load(args[0], args[1])
    r = read_json(args[2], "the module listing")
    if r.get("ok") is not True:
        fail(f"{args[2]} is not a module listing")
    mods = modules_of(r, args[2])
    if mods != plan["modules"]:
        diff = sorted(set(mods.items()) ^ set(plan["modules"].items()))
        fail(
            f"the replay would import other modules than the run's ({len(diff)}): "
            + "; ".join(f"{m} at {p}" for m, p in diff[:10])
        )
    print(f"closure: the run's {len(mods)} sealed modules")


def receipt(args):
    if len(args) != 3:
        fail("usage: plan.py receipt RUN_JSON SHA256 RECEIPT_JSON")
    plan = load(args[0], args[1])
    r = read_json(args[2], "the replay receipt")
    checker = r.get("checker") if isinstance(r.get("checker"), dict) else {}
    tc = r.get("toolchain")
    want = {
        "theorem": (r.get("theorem"), plan["replay"]["theorem"]),
        "statement": (r.get("statement"), plan["replay"]["statement"]),
        "certify executable": (
            checker.get("tool_sha256"),
            plan["tools"]["certify"]["sha256"],
        ),
        "toolchain": (real(tc) if isinstance(tc, str) else tc, plan["toolchain"]),
        "sorry": (r.get("sorry_present"), False),
        "unaccounted": (r.get("unaccounted"), []),
    }
    bad = [f"{k} {got!r}, not {exp!r}" for k, (got, exp) in want.items() if got != exp]
    n = r.get("closure")
    if not isinstance(n, int) or n <= 0 or r.get("replayed_count") != n:
        bad.append(f"replayed {r.get('replayed_count')!r} of {n!r} constants")
    if bad:
        fail(f"{args[2]} is not a replay of the run's theorem: " + "; ".join(bad))
    print(f"receipt: {n} constants of {plan['replay']['theorem']} replayed")


def digest_of(args):
    if len(args) != 3:
        fail("usage: plan.py digest RUN_JSON SHA256 PATH")
    plan = load(args[0], args[1])
    p = os.path.join(plan["lean_dir"], args[2])
    if p not in plan["files"]:
        fail(f"{args[0]} records no {args[2]}")
    print(plan["files"][p])


def main():
    cmds = {
        "seal": seal,
        "sealed": sealed,
        "bind": bind,
        "write": write,
        "verify": verify,
        "field": field,
        "closure": closure,
        "receipt": receipt,
        "digest": digest_of,
    }
    if len(sys.argv) < 2 or sys.argv[1] not in cmds:
        fail("usage: plan.py " + "|".join(cmds) + " ...")
    cmds[sys.argv[1]](sys.argv[2:])


if __name__ == "__main__":
    main()
