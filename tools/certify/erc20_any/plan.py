#!/usr/bin/env python3
"""The run manifest of an erc20_any run: the resolved artifacts check-final accepted, which the
kernel replay and the negatives consume instead of the checkout.

    plan.py seal OUT --closure LISTING --toolchain DIR
    plan.py sealed SEAL_JSON SHA256 [--root DIR]
    plan.py bind FRESH_JSON STATEMENT_LEAN
    plan.py claim-env FRESH_JSON STATEMENT_LEAN --pins PINS
    plan.py claim FRESH_JSON STATEMENT_LEAN --pins PINS
    plan.py preflight SEAL_JSON SHA256 TOOLCHAIN_FILES [--record FILE]
    plan.py pinned ENV_LOG --pins P --pins-sha SHA256 --seal S --seal-sha SHA256
                   --toolchain-files F [--record FILE]
    plan.py pins LIB_DIR...
    plan.py write LEAN_DIR WORK --fresh F --statement S --check-final C --bind B --bind-log L
                  --bind-time T --claim B --claim-log L --claim-time T --claim-env B
                  --claim-env-log L --claim-env-time T --gen-check L
                  --gen-check-time T --pins P --pins-sha SHA256 --toolchain-files F
                  --runner-files F --session F --seal F --seal-sha SHA256 --certify-sha SHA256
                  --solar BIN [--root DIR] [--record FILE]
    plan.py verify RUN_JSON SHA256 [--root DIR] [--record FILE]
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
replaced, with each module's olean (relative to the snapshot), each file's SHA-256 and every
stamp, and prints its SHA-256 (also OUT/seal.json.sha256). It refuses an OUT that already holds a
snapshot. Every later step reads the snapshot in confine.py's private session, where it is the
session's own copy at SEALED_ROOT, checked against the seal, with LEAN_PATH and LEAN_SYSROOT naming
only it. sealed refuses unless the snapshot (at --root, by default where it was sealed) is exactly
the sealed files and directories: none extra or missing, none changed, no symlink and nothing
writable, and where it was sealed none with another stamp (a copy elsewhere has its own); the
root's own problems are reported first.

bind prints the Lean source that binds the checked theorem to the fresh emit, run in the session
after check-final: STATEMENT_LEAN, the statement module gen.py --check generated, must have the
claim's shape (one runtimeBytes, the fresh emit's runtime bytes, and a Statement whose last
conjunct is Expected src specAny runtimeBytes and Expected src specScoped runtimeBytes and which
binds the stage export's bytecode to runtimeBytes). The source imports Lean alone and reads the
checked environment, the closure of erc20_any.Final, from the snapshot as data (importModules
with loadExts := false, as certify reads it): no initializer, macro, elaborator, attribute or
other code of its modules runs, and nothing of them is in scope. It checks that Final.final is a
theorem whose type is Final.Statement and that the claim, the statement's last conjunct, is
exactly EXPECTED applied to Final.src, specAny or specScoped and runtimeBytes after the same
closed arguments, and prints the module of every constant the claim reaches ("module M") and a
canonical text of each constant of Final it reaches ("claim TEXT"); a reached constant of the
statement module must be under Final. claim prints the source that elaborates the statement's
definitions again, runtimeBytes among them, without Statement, in Certified.erc20_any.Claim,
importing only those of the statement's imports the base pins hold (and Lean.Elab.Command), and
prints the same texts for the constants src, specAny, specScoped and runtimeBytes reach there,
and every module of its environment ("env M"). claim-env prints the source that lists that
environment without running any of its modules: the closure of the claim's imports read as data
("env M"). preflight refuses a snapshot whose lib holds a module with the name of a module of the
recorded toolchain (TOOLCHAIN_FILES, the session's list, must hash to --record), which lean would
load in its place. pinned refuses, before the claim's lean process runs, unless every module of
the claim's environment (ENV_LOG, claim-env's listing) resolves, as Lean resolves it in the
session (the snapshot's lib, then its sys/lib/lean, then the toolchain), to the base pins' files
or the recorded toolchain's: each of its LOAD_EXTS files (.olean, .olean.private, .olean.server,
.ir and .ir.sig, what Lean opens to import a module; the .ir files hold the code the interpreter
runs for it), present exactly where the pins have it. pins prints the base pins of a build: every
LOAD_EXTS file under each LIB_DIR with its SHA-256, as the independently built and admitted base
gives them.

write records, after a passing session, WORK/run.json: the checkout and its HEAD, the replay's
module, theorem and statement, the fresh emit's runtime bytes, the flattened port's SHA-256
(source), check-final's message, the
certify and solar executables, the toolchain and the SHA-256 of its file list, the seal, the
pins, the session's outputs (each file of WORK it read, by name and SHA-256: verify finds them
beside the manifest), the digest of every input file of the generation (the generated modules,
the proof, the flattened port and its imported AST, the stage export and its options, the
lakefile and lake manifest), and every module of the final theorem's closure. It refuses unless
the seal holds at --root (by default SEALED_ROOT), check-final read every module from the
snapshot there and no other, the session's toolchain list is the one --record (by default
tools/certify/toolchain.sha256) records and the snapshot's toolchain modules are its files, the
session record names this seal and certify, and the solar executable and flattened port (the
checkout's, its digest among the files; the manifest's source) its generation step compiled from
sealed copies, gen.py --check accepted the generation, the binding,
the claim and the listing of its environment are the generated statement's and passed, the
binding and the claim printed the same claim texts, the claim's environment is the one listed
before it ran, no lib module of the snapshot is a toolchain module's, and every module the checked
claim reaches and every module of the claim's environment resolves, as Lean resolves it in the
session, to the base pins' files or the recorded toolchain's, apart from the statement module. It writes
the manifest read-only, never replacing one, and prints its SHA-256 (also WORK/run.json.sha256).

verify refuses unless RUN_JSON has SHA256, every recorded file still has its digest, the seal
holds (at --root: bytes, and stamps where it was sealed) and the run's toolchain is the one
--record records. field
prints one value (a dotted KEY) of the manifest with SHA256. closure refuses unless a module
listing (check-final --closure) resolves exactly the manifest's modules to the same paths. receipt
refuses unless a replay receipt (certify replay --receipt) replayed the manifest's theorem and
statement with the manifest's certify executable and the session's toolchain, every constant of
the closure accounted for and no sorry. digest prints the recorded SHA-256 of an input file (PATH
relative to the checkout).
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
SCHEMA = "erc20_any-run/4"
SEAL_SCHEMA = "erc20_any-seal/3"
FINAL_NS = f"Certified.{NAME}.Final"
CLAIM_NS = f"Certified.{NAME}.Claim"
STATEMENT_MOD = f"{NAME}.Statement"
# The claim's predicate: each conjunct of the claim applies it to src, a spec and runtimeBytes.
EXPECTED = "SolidCore.Verify.Generic.Expected"
# The private session's root (confine.py): the sealed snapshot is mounted at SEALED_ROOT and the
# toolchain at TC_ROOT.
ROOT = "/var/tmp/erc20_any"
SEALED_ROOT = f"{ROOT}/sealed"
TC_ROOT = f"{ROOT}/tc"
# The files of a module Lean opens when it imports it: on the recorded toolchain an import fails
# when any of them is unreadable, also with loadExts := false, and never opens the .ilean. The .ir
# and .ir.sig hold the code the interpreter runs for the module (its initializers, macros,
# elaborators and attributes), so the pins cover them with the constants.
LOAD_EXTS = (".olean", ".olean.private", ".olean.server", ".ir", ".ir.sig")
RECORD = pathlib.Path(__file__).resolve().parent.parent / "toolchain.sha256"
# The statement's claim and its bytes conjunct, as gen.py writes them: the byte argument of both
# Expected conjuncts is runtimeBytes, which the stage export's bytecode equals.
CLAIM = "  Expected src specAny runtimeBytes ∧ Expected src specScoped runtimeBytes"
BYTES_CONJUNCT = "  SolarTV.Export.UniswapV2ERC20.bytecode = runtimeBytes ∧"
# The stage export's constants the statement names, with their types: generated per run in
# modules the base pins do not hold, so the claim declares each as an axiom of its type (a
# stand-in), and the binding requires the checked one to be a definition of the same type.
STAGE = {
    "SolarTV.Export.UniswapV2ERC20.Manifest.sources": "List (String × String)",
    "SolarTV.Export.UniswapV2ERC20.Manifest.compiler": "String",
    "SolarTV.Export.UniswapV2ERC20.Manifest.arguments": "List String",
    "SolarTV.Export.UniswapV2ERC20.Manifest.evmVersion": "String",
    "SolarTV.Export.UniswapV2ERC20.Manifest.optimization": "String",
    "SolarTV.Export.UniswapV2ERC20.Manifest.stages": "List (String × String × String × String)",
    "SolarTV.Export.UniswapV2ERC20.bytecode": "List Nat",
}
STOP = ", ".join(f'"{n}"' for n in STAGE)
# The generated module each stage constant must be defined in, which the statement module imports:
# a stage constant defined anywhere else (the statement module among them) is not the export's.
STAGE_MODULE = {
    n: "uv2_erc20.gen.UniswapV2ERC20."
    + (
        "Manifest"
        if n.startswith("SolarTV.Export.UniswapV2ERC20.Manifest.")
        else "Bytecode"
    )
    for n in STAGE
}
HOMES = ", ".join(f'("{n}", "{m}")' for n, m in STAGE_MODULE.items())
# Past one tick of the coarsest file-time clock: a write after the seal's stamps changes a ctime.
SETTLE = 0.1
EXTS = (".olean", ".olean.private", ".olean.server", ".ilean", ".ir", ".ir.sig")
# The flattened port solar compiles.
FLAT = "scripts/verify/uniswap-v2/UniswapV2ERC20.sol"
INPUTS = (
    "lakefile.lean",
    "lake-manifest.json",
    "Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean",
    "Contracts/UniswapV2/ERC20/Source.lean",
    FLAT,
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
        rows[m] = f"{root}/{rel}.olean"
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


def seal_problems(s, root=None):
    """Why the snapshot, at ROOT (by default where it was sealed), is not exactly the sealed files,
    or []. The root's own problems come first. At any other ROOT the snapshot is a copy, such as
    confine.py's (new files the session wrote and hashed), and the stamps, which are the copy's,
    are not compared."""
    snap = root or s["snapshot"]
    st = os.lstat(snap) if os.path.lexists(snap) else None
    if st is None or not stat.S_ISDIR(st.st_mode):
        return [f"{snap} is not a directory"]
    copy = os.path.realpath(snap) != os.path.realpath(s["snapshot"])
    bad = [f"{snap} is writable"] if st.st_mode & 0o222 else []
    if not copy and stamp(snap) != s["dirs"].get("."):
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
                elif not copy and stamp(p) != s["dirs"][rel]:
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
            if not copy and want is not None and stamp(p) != s["stamps"].get(rel):
                bad.append(f"{rel} was modified after the seal")
    bad += [f"{rel} is missing" for rel in s["files"] if rel not in seen]
    bad += [f"{rel}/ is missing" for rel in s["dirs"] if rel not in seen_dirs]
    for m, key in s["modules"].items():
        if key not in s["files"]:
            bad.append(f"the olean of {m} is not in the snapshot")
    return bad


def load_seal(path, sha, root=None):
    s = load(path, sha, SEAL_SCHEMA, "seal")
    if bad := seal_problems(s, root):
        fail(f"the snapshot is not the sealed one ({len(bad)}): " + "; ".join(bad[:10]))
    return s


def sealed(args):
    if len(args) not in (2, 4) or len(args) == 4 and args[2] != "--root":
        fail("usage: plan.py sealed SEAL_JSON SHA256 [--root DIR]")
    s = load_seal(args[0], args[1], args[3] if len(args) == 4 else None)
    print(f"sealed: {len(s['files'])} files of {len(s['modules'])} modules")


# The canonical text of a constant of the claim's namespace, and the walk from the claim's roots,
# shared by the binding (in the checked environment, namespace FINAL_NS) and the claim (in an
# environment of pinned modules alone, namespace CLAIM_NS). A name under the namespace is written
# relative to it; strings and name parts carry their byte length, so the text is injective; a
# theorem's proof is left out (it does not change what the theorem states); metadata and binder
# names (which hold the elaborating module's hygiene) are dropped, as the kernel ignores them.
ENC = """namespace ERC20AnyEnc
open Lean

def str (s : String) : String := toString s.utf8ByteSize ++ ":" ++ s

def nm (n : Name) : String := match n with
  | .anonymous => "_"
  | .str q s => nm q ++ "." ++ str s
  | .num q k => nm q ++ "#" ++ toString k

def name (p : Name) (n : Name) : String :=
  if p.isPrefixOf n then "@" ++ nm (n.replacePrefix p .anonymous) else nm n

partial def level : Level → String
  | .zero => "0"
  | .succ l => "(s " ++ level l ++ ")"
  | .max a b => "(m " ++ level a ++ " " ++ level b ++ ")"
  | .imax a b => "(i " ++ level a ++ " " ++ level b ++ ")"
  | .param n => "(p " ++ nm n ++ ")"
  | .mvar _ => "(?)"

def bi : BinderInfo → String
  | .default => "d" | .implicit => "i" | .strictImplicit => "s" | .instImplicit => "c"

partial def expr (p : Name) : Expr → String
  | .bvar i => s!"(b {i})"
  | .fvar _ => "(?f)"
  | .mvar _ => "(?m)"
  | .sort l => "(t " ++ level l ++ ")"
  | .const n us => "(c " ++ name p n ++ String.join (us.map (" " ++ level ·)) ++ ")"
  | .app f a => "(a " ++ expr p f ++ " " ++ expr p a ++ ")"
  | .lam _ t b i => "(l " ++ bi i ++ " " ++ expr p t ++ " " ++ expr p b ++ ")"
  | .forallE _ t b i => "(f " ++ bi i ++ " " ++ expr p t ++ " " ++ expr p b ++ ")"
  | .letE _ t v b d =>
    "(e " ++ toString d ++ " " ++ expr p t ++ " " ++ expr p v ++ " " ++ expr p b ++ ")"
  | .lit (.natVal k) => s!"(n {k})"
  | .lit (.strVal s) => "(x " ++ str s ++ ")"
  | .mdata _ e => expr p e
  | .proj s i e => "(j " ++ name p s ++ s!" {i} " ++ expr p e ++ ")"

def const (p : Name) (c : ConstantInfo) : Except String String := do
  let k ← match c with
    | .defnInfo d => pure (match d.safety with
      | .safe => "def" | .unsafe => "unsafe" | .partial => "partial")
    | .thmInfo _ => pure "theorem"
    | .opaqueInfo _ => pure "opaque"
    | _ => throw s!"{c.name} is not a definition or a theorem"
  let v := match c with
    | .thmInfo _ => "-"
    | _ => ((c.value? (allowOpaque := true)).map (expr p)).getD "-"
  return k ++ " " ++ name p c.name ++ " [" ++ ",".intercalate (c.levelParams.map nm) ++ "] " ++
    expr p c.type ++ " " ++ v

/-- Every constant ROOTS reach through types, values (not theorems' proofs) and inductives'
constructors: the modules of the imported ones, and the text of each one under P. A constant of
STOP is a stand-in: its name and type alone ("stage" text), its value and module not followed
(with DEFS it must be a definition, of the module HOMES gives it). A reached constant of the module
OWN must be under P, where its text is compared. -/
def reach (env : Environment) (p : Name) (own : Name) (stop : Array Name) (defs : Bool)
    (homes : Array (Name × Name)) (roots : Array Name) :
    Except String (Array Name × Array String × Array String) := do
  let mut todo := roots
  let mut seen : NameSet := {}
  let mut modSeen : NameSet := {}
  let mut mods : Array Name := #[]
  let mut encs : Array String := #[]
  let mut stages : Array String := #[]
  while !todo.isEmpty do
    let n := todo.back!
    todo := todo.pop
    if seen.contains n then continue
    seen := seen.insert n
    let some c := env.find? n | throw s!"{n} is not defined"
    if stop.contains n then
      if defs then
        if !(c matches .defnInfo _) then throw s!"{n} is not a definition"
        let some (_, h) := homes.find? (·.1 == n) | throw s!"{n} has no stage module"
        let m := (env.getModuleIdxFor? n).map (env.header.moduleNames[·]!)
        unless m == some h do throw s!"{n} is not defined in {h}"
      stages := stages.push (nm n ++ " [" ++ ",".intercalate (c.levelParams.map nm) ++ "] " ++
        expr p c.type)
      todo := todo ++ c.type.getUsedConstants
      continue
    if let some i := env.getModuleIdxFor? n then
      let m := env.header.moduleNames[i]!
      if m == own && !p.isPrefixOf n then throw s!"{n} of {m} is not under {p}"
      unless modSeen.contains m do
        modSeen := modSeen.insert m
        mods := mods.push m
    if p.isPrefixOf n then encs := encs.push (← const p c)
    let v := match c with | .thmInfo _ => none | _ => c.value? (allowOpaque := true)
    todo := todo ++ c.type.getUsedConstants ++ (v.map (·.getUsedConstants)).getD #[]
    match c with
    | .inductInfo i => todo := todo ++ i.ctors.toArray
    | .ctorInfo i => todo := todo.push i.induct
    | .recInfo i => todo := todo ++ i.all.toArray
    | _ => pure ()
  return (mods, encs, stages)

end ERC20AnyEnc

"""

# The binding, in a lean process that imports Lean alone: the checked environment, the import
# closure of @M@ read from the snapshot's files with loadExts := false (as certify reads it), so no
# initializer, macro, elaborator, attribute or other code of its modules runs, and nothing it holds
# is in scope of this source. The imports the statement module's .olean records must be exactly
# those of the header of the generated statement module (@IMPORTS@, parsed as Lean parses a
# header, with the implicit Init), each with its flags: the checked statement is elaborated over
# the modules the generated text names, not over a module that stands between them.
# FINAL_NS.final must be a theorem whose type is FINAL_NS.Statement; the claim, the last conjunct
# of FINAL_NS.Statement, must be exactly EXPECTED applied to FINAL_NS.src,
# specAny and runtimeBytes, and to src, specScoped and runtimeBytes, after the same closed
# arguments. Then what FINAL_NS.Statement, every conjunct of it, reaches: the module of every
# constant ("module M"), the text of each constant of FINAL_NS ("claim TEXT") and the name and type
# of each stage export constant of STAGE ("stage TEXT"), which must be a definition of its
# STAGE_MODULE and whose value and module are not followed; one per line. A constant of the
# statement module it reaches must be under FINAL_NS.
BIND_RUN = """open Lean in
#eval show IO Unit from do
  let fail (m : String) : IO Unit := throw (IO.userError ("bind: " ++ m))
  let env ← importModules #[{ module := "@M@".toName }] {} (loadExts := false)
  let sm := "@S@".toName
  let (want, _, msgs) ← Elab.parseImports "@IMPORTS@" none
  if msgs.hasErrors then fail "the generated statement's imports do not parse"
  let some si := env.getModuleIdx? sm | fail s!"the checked environment has no module {sm}"
  let key := fun (i : Import) => (i.module, i.importAll, i.isExported, i.isMeta)
  let got := env.header.moduleData[si]!.imports
  unless Array.map key got == Array.map key want do
    fail s!"{sm} imports {Array.map (fun (i : Import) => i.module) got}, not the generated statement's {Array.map (fun (i : Import) => i.module) want}"
  let f := "@F@".toName
  let andN := "And".toName
  let fin := f ++ "final".toName
  let some fi := env.find? fin | fail s!"the checked environment has no {fin}"
  unless (fi matches .thmInfo _) && fi.type == .const (f ++ "Statement".toName) [] do
    fail s!"{fin} is not a theorem whose type is {f}.Statement"
  let some st := env.find? (f ++ "Statement".toName) | fail s!"no {f}.Statement"
  let some v := st.value? | fail s!"{f}.Statement is not a definition"
  let mut c := v.consumeMData
  while c.isAppOfArity andN 2 && c.appArg!.consumeMData.isAppOfArity andN 2 do
    c := c.appArg!.consumeMData
  unless c.isAppOfArity andN 2 do fail s!"{f}.Statement is not a conjunction"
  let mut pre : Option (Array Expr) := none
  for (e, s) in [(c.appFn!.appArg!.consumeMData, "specAny"), (c.appArg!.consumeMData, "specScoped")] do
    let args := e.getAppArgs
    let n := args.size
    let lead := args.extract 0 (n - 3)
    unless e.getAppFn == .const "@E@".toName [] && n ≥ 3 &&
        args[n - 3]! == .const (f ++ "src".toName) [] &&
        args[n - 2]! == .const (f ++ s.toName) [] &&
        args[n - 1]! == .const (f ++ "runtimeBytes".toName) [] &&
        lead.all (fun a => !a.hasLooseBVars && !a.hasFVar && !a.hasMVar) do
      fail s!"the claim of {f}.Statement is not @E@ src {s} runtimeBytes"
    if let some q := pre then
      unless q == lead do fail "the claim's conjuncts differ before src"
    pre := some lead
  let stop := #[@STOP@].map String.toName
  let homes := #[@HOMES@].map fun (n, m) => (n.toName, m.toName)
  match ERC20AnyEnc.reach env f "@S@".toName stop true homes #[f ++ "Statement".toName] with
  | .error e => fail e
  | .ok (mods, encs, stages) =>
    for m in mods.qsort (·.toString < ·.toString) do IO.println s!"module {m}"
    for e in encs.qsort (· < ·) do IO.println s!"claim {e}"
    for e in stages.qsort (· < ·) do IO.println s!"stage {e}"
"""

# In the claim's environment (pinned modules alone): every module of the environment ("env M"),
# the text of each constant of CLAIM_NS that CLAIM_NS.Statement reaches ("claim TEXT") and the name
# and type of each stand-in of STAGE it reaches ("stage TEXT").
CLAIM_RUN = """open Lean Elab Command in
run_cmd do
  let env ← getEnv
  let p := "@C@".toName
  let stop := #[@STOP@].map String.toName
  match ERC20AnyEnc.reach env p .anonymous stop false #[] #[p ++ "Statement".toName] with
  | .error e => throwError "claim: {e}"
  | .ok (_, encs, stages) =>
    for m in env.header.moduleNames.qsort (·.toString < ·.toString) do IO.println s!"env {m}"
    for e in encs.qsort (· < ·) do IO.println s!"claim {e}"
    for e in stages.qsort (· < ·) do IO.println s!"stage {e}"
"""

# The claim's environment, listed before any of its modules runs: in a lean process that imports
# Lean alone, the import closure of the claim's imports read with loadExts := false, every module
# of it ("env M").
CLAIM_ENV_RUN = """open Lean in
#eval show IO Unit from do
  let env ← importModules #[@I@] {} (loadExts := false)
  for m in env.header.moduleNames.qsort (·.toString < ·.toString) do IO.println s!"env {m}"
"""


def statement_parts(text, runtime):
    """The statement module's imports and body, refused unless it has the claim's shape: one
    FINAL_NS namespace and no other mention of Final, one runtimeBytes that is RUNTIME, one
    Statement whose last conjunct is CLAIM and which holds BYTES_CONJUNCT, and an import of the
    STAGE_MODULE of every stage constant it names."""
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
    for ref in re.findall(r"SolarTV\.Export\.[\w.]*", "\n".join(body)):
        const = ref.removesuffix(".take")
        if const not in STAGE:
            fail(
                f"the statement module names {ref}, which is not a stage constant it may name"
            )
        if f"import {STAGE_MODULE[const]}" not in imports:
            fail(
                f"the statement module names {ref} but does not import {STAGE_MODULE[const]}"
            )
    return imports, body


def bind_source(runtime, statement):
    """The binding of the checked theorem to the fresh emit: STATEMENT, the statement module
    gen.py --check generated, must have the claim's shape (statement_parts); the source reads the
    checked environment as data (BIND_RUN), refuses unless the statement module it holds was built
    with exactly STATEMENT's imports, and prints what the checked statement, every conjunct,
    reaches. Those texts are compared with the claim's (claim_source), which elaborates
    STATEMENT's own text, its Statement and runtimeBytes included."""
    imports, _ = statement_parts(statement, runtime)
    for i in imports:
        if not re.fullmatch(
            r"import [A-Za-z_][A-Za-z0-9_]*(\.[A-Za-z_][A-Za-z0-9_]*)*", i
        ):
            fail(f"the statement module has an import the binding cannot name: {i!r}")
    return (
        "import Lean\n\n"
        + "-- Written by plan.py bind: the checked environment, read from the snapshot as data,\n"
        + "-- and the claim of its statement.\n\n"
        + ENC
        + BIND_RUN.replace("@M@", f"{NAME}.Final")
        .replace("@F@", FINAL_NS)
        .replace("@E@", EXPECTED)
        .replace("@S@", STATEMENT_MOD)
        .replace("@STOP@", STOP)
        .replace("@HOMES@", HOMES)
        .replace("@IMPORTS@", "".join(i + "\\n" for i in imports))
    )


def claim_imports(runtime, statement, pins):
    """The imports of the claim: those of the statement module's imports the base pins hold, then
    Lean.Elab.Command."""
    imports, _ = statement_parts(statement, runtime)
    mods = pinned_modules(pins)
    keep = [i for i in imports if i[len("import ") :].strip() in mods]
    if not keep:
        fail("the statement module imports no pinned module")
    return keep + ["import Lean.Elab.Command"]


def claim_env_source(runtime, statement, pins):
    """The listing of the claim's environment (CLAIM_ENV_RUN), which runs none of its modules."""
    mods = [
        i[len("import ") :].strip() for i in claim_imports(runtime, statement, pins)
    ]
    return (
        "import Lean\n\n"
        + "-- Written by plan.py claim-env: the modules of the claim's environment, read as data.\n\n"
        + CLAIM_ENV_RUN.replace(
            "@I@", ", ".join(f'{{ module := "{m}".toName }}' for m in mods)
        )
    )


def claim_source(runtime, statement, pins):
    """The statement elaborated again where only pinned modules are imported: the statement
    module's whole text, its Statement included, in CLAIM_NS, importing those of its imports the
    base pins hold, with each stage export constant it names (STAGE) declared as an axiom of its
    type; then the text of every constant of CLAIM_NS that CLAIM_NS.Statement reaches, the
    stand-ins it reaches and every module of the environment. A module that is not pinned cannot
    change how the statement elaborates: no notation, instance or macro of it is in scope."""
    _, body = statement_parts(statement, runtime)
    keep = claim_imports(runtime, statement, pins)
    stand_ins = "".join(f"axiom {n} : {ty}\n" for n, ty in STAGE.items())
    rest = (
        ("\n".join(body) + "\n")
        .replace(
            f"namespace {FINAL_NS}",
            "-- The stage export's constants, which only modules the base pins do not hold define.\n"
            + stand_ins
            + f"\nnamespace {CLAIM_NS}",
        )
        .replace(f"end {FINAL_NS}", f"end {CLAIM_NS}")
        .strip("\n")
    )
    return (
        "\n".join(keep)
        + "\n\n"
        + "-- Written by plan.py claim: the statement module, elaborated again in\n"
        + f"-- {CLAIM_NS} with only the pinned modules it imports.\n\n"
        + rest
        + "\n\n"
        + ENC
        + CLAIM_RUN.replace("@C@", CLAIM_NS).replace("@STOP@", STOP)
    )


def read_pins(path, sha):
    """The base pins (plan.py pins of the admitted base build): module file -> SHA-256."""
    try:
        body = pathlib.Path(path).read_bytes()
    except OSError as e:
        fail(f"cannot read the base pins: {e}")
    if hashlib.sha256(body).hexdigest() != sha:
        fail(f"{path} is not the base pins with SHA-256 {sha}")
    pins = {}
    for ln in body.decode().splitlines():
        m = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9_./«»'!?-]+)", ln)
        if (
            not m
            or m[2] in pins
            or ".." in m[2].split("/")
            or not m[2].endswith(LOAD_EXTS)
        ):
            fail(f"{path}: bad pin line {ln[:120]!r}")
        pins[m[2]] = m[1]
    if not pins:
        fail(f"{path} pins nothing")
    return pins


def pinned_modules(pins):
    return {k[: -len(".olean")].replace("/", ".") for k in pins if k.endswith(".olean")}


def pin_problem(m, s, pins, tcl):
    """Why module M, resolved as Lean resolves it in the session (the snapshot's lib, then its
    sys/lib/lean, then the toolchain), is not the base build's or the recorded toolchain's, or
    None."""
    rel = m.replace(".", "/")
    files = s["files"]
    if f"lib/{rel}.olean" in files:
        for ext in LOAD_EXTS:
            got, want = files.get(f"lib/{rel}{ext}"), pins.get(f"{rel}{ext}")
            if got != want:
                return f"{m} is not the pinned base build's ({rel}{ext})"
        return None
    if f"sys/lib/lean/{rel}.olean" in files:
        for ext in LOAD_EXTS:
            got = files.get(f"sys/lib/lean/{rel}{ext}")
            if got is not None and got != tcl.get(f"./lib/lean/{rel}{ext}"):
                return f"{m} is not the recorded toolchain's"
        return None
    if f"./lib/lean/{rel}.olean" in tcl:
        return None
    return f"{m} is in neither the snapshot nor the toolchain"


def shadow_problems(s, tcl):
    """The snapshot's lib modules that have a module name of the recorded toolchain (TCL, its file
    list): Lean would load them for the toolchain's module, before the toolchain."""
    bad = set()
    for key in s["files"]:
        if key.startswith("lib/"):
            rel = key[len("lib/") :]
            for ext in (*LOAD_EXTS, ".ilean"):
                if rel.endswith(ext):
                    rel = rel[: -len(ext)]
                    break
            if f"./lib/lean/{rel}.olean" in tcl:
                bad.add(f"lib/{rel} is the toolchain's module {rel.replace('/', '.')}")
    return sorted(bad)


def toolchain_problems(s, tcl):
    """Why the snapshot's sys tree, on Lean's search path in the session (LEAN_PATH and
    LEAN_SYSROOT), is not the recorded toolchain's (TCL, its file list): every file of it must be
    under sys/lib/lean with the digest of the toolchain's file at the same path, and each module
    there must have exactly the LOAD_EXTS files the toolchain has for it, which Lean opens beside
    the .olean it finds."""
    files = s["files"]
    bad, mods = set(), set()
    for key, d in files.items():
        if not key.startswith("sys/"):
            continue
        rest = key.removeprefix("sys/lib/lean/")
        if rest == key:
            bad.add(f"{key} is not under sys/lib/lean")
            continue
        if tcl.get(f"./lib/lean/{rest}") != d:
            bad.add(f"{key} is not the recorded toolchain's")
        if rest.endswith(".olean"):
            mods.add(rest.removesuffix(".olean"))
    for rel in mods:
        for ext in LOAD_EXTS:
            ours = f"sys/lib/lean/{rel}{ext}" in files
            if ours != (f"./lib/lean/{rel}{ext}" in tcl):
                bad.add(
                    f"sys/lib/lean/{rel}{ext} is "
                    + ("not the toolchain's" if ours else "missing beside its module")
                )
    return sorted(bad)


def preflight(args):
    """Before any lean process of the session: every file of the snapshot's sys tree is the
    recorded toolchain's (toolchain_problems) and no module of the snapshot's lib has the name of
    a module of the recorded toolchain, so the Lean that bind, claim-env and claim import is the
    toolchain's."""
    (seal_json, seal_sha, tc_files), f = flags(
        args,
        3,
        ("record",),
        "plan.py preflight SEAL_JSON SHA256 TOOLCHAIN_FILES [--record FILE]",
    )
    s = load(seal_json, seal_sha, SEAL_SCHEMA, "seal")
    tcl = toolchain_files(tc_files, f.get("record", RECORD))
    if bad := toolchain_problems(s, tcl):
        fail(
            f"the snapshot's sys tree is not the recorded toolchain's ({len(bad)}): "
            + "; ".join(bad[:10])
        )
    if bad := shadow_problems(s, tcl):
        fail(f"the snapshot shadows the toolchain ({len(bad)}): " + "; ".join(bad[:10]))
    print(
        "preflight: the snapshot's sys tree is the toolchain's and no module of its lib is a "
        "toolchain module"
    )


def pinned_problems(env_mods, s, pins, tcl):
    return [x for m in env_mods if (x := pin_problem(m, s, pins, tcl))]


def pinned(args):
    """Before the claim's lean process imports its modules (and runs their initializers and
    code): every module of the claim's environment (claim-env's listing, ENV_LOG) resolves to the
    base pins' files or the recorded toolchain's, each of its LOAD_EXTS files."""
    (env_log,), f = flags(
        args,
        1,
        ("pins", "pins-sha", "seal", "seal-sha", "toolchain-files", "record"),
        "plan.py pinned ENV_LOG --pins P --pins-sha SHA256 --seal S --seal-sha SHA256 "
        "--toolchain-files F [--record FILE]",
    )
    for k in ("pins", "pins-sha", "seal", "seal-sha", "toolchain-files"):
        if k not in f:
            fail(f"plan.py pinned needs --{k}")
    s = load(f["seal"], f["seal-sha"], SEAL_SCHEMA, "seal")
    tcl = toolchain_files(f["toolchain-files"], f.get("record", RECORD))
    pins = read_pins(f["pins"], f["pins-sha"])
    env_mods = lines_of(env_log, ("env",))["env"]
    if not env_mods:
        fail(f"{env_log} lists no module")
    bad = (
        toolchain_problems(s, tcl)
        + shadow_problems(s, tcl)
        + pinned_problems(env_mods, s, pins, tcl)
    )
    if bad:
        fail(
            f"the claim's environment holds modules that are not pinned ({len(bad)}): "
            + "; ".join(bad[:10])
        )
    print(f"pinned: the {len(env_mods)} modules of the claim's environment")


def pins_cmd(args):
    """Prints the base pins of a build: every module file under each LIB directory."""
    if not args:
        fail("usage: plan.py pins LIB_DIR...")
    rows = {}
    for lib in args:
        for d, _, fs in os.walk(lib):
            for n in fs:
                if n.endswith(LOAD_EXTS):
                    rel = os.path.relpath(os.path.join(d, n), lib)
                    if rel in rows:
                        fail(f"{rel} is in two of the build's libraries")
                    rows[rel] = digest(os.path.join(d, n))
    if not rows:
        fail("no module files under " + " ".join(args))
    for rel in sorted(rows, key=os.fsencode):
        print(f"{rows[rel]}  {rel}")


def claim(args):
    if len(args) != 4 or args[2] != "--pins":
        fail("usage: plan.py claim FRESH_JSON STATEMENT_LEAN --pins PINS")
    try:
        statement = pathlib.Path(args[1]).read_text()
        pins_body = pathlib.Path(args[3]).read_bytes()
    except OSError as e:
        fail(f"cannot read the statement module or the pins: {e}")
    pins = read_pins(args[3], hashlib.sha256(pins_body).hexdigest())
    sys.stdout.write(claim_source(runtime_of(args[0]), statement, pins))


def claim_env(args):
    if len(args) != 4 or args[2] != "--pins":
        fail("usage: plan.py claim-env FRESH_JSON STATEMENT_LEAN --pins PINS")
    try:
        statement = pathlib.Path(args[1]).read_text()
        pins_body = pathlib.Path(args[3]).read_bytes()
    except OSError as e:
        fail(f"cannot read the statement module or the pins: {e}")
    pins = read_pins(args[3], hashlib.sha256(pins_body).hexdigest())
    sys.stdout.write(claim_env_source(runtime_of(args[0]), statement, pins))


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


def lines_of(path, kinds):
    """A binding or claim log: each line KIND VALUE with KIND one of KINDS, nothing else."""
    rows = {k: [] for k in kinds}
    for ln in pathlib.Path(path).read_text().splitlines():
        k, _, v = ln.partition(" ")
        if k not in rows or not v:
            fail(f"{path} printed something else: {ln[:160]!r}")
        rows[k].append(v)
    return rows


def toolchain_files(path, record):
    """The session's toolchain list (confine.py), which must hash to RECORD's digest."""
    body = pathlib.Path(path).read_bytes()
    want = pathlib.Path(record).read_text().strip()
    if hashlib.sha256(body).hexdigest() != want:
        fail(f"{path} is not the toolchain list {record} records")
    tcl = {}
    for ln in body.decode().splitlines():
        tcl[ln[66:]] = ln[:64]
    return tcl


def write(args):
    if len(args) < 2:
        fail("usage: plan.py write LEAN_DIR WORK --fresh ... (see the module docs)")
    lean, work = pathlib.Path(real(args[0])), pathlib.Path(real(args[1]))
    run_json = work / "run.json"
    if run_json.exists() or (work / "run.json.sha256").exists():
        fail(f"{run_json} exists: a run manifest is never replaced")

    def own(flag):
        p = pathlib.Path(real(opt(args, flag)))
        if p.parent != work or not p.is_file():
            fail(f"{flag} {p} is not a file of {work}")
        return p

    names = {
        k: own(f"--{k}")
        for k in (
            "fresh",
            "statement",
            "check-final",
            "bind",
            "bind-log",
            "bind-time",
            "claim",
            "claim-log",
            "claim-time",
            "claim-env",
            "claim-env-log",
            "claim-env-time",
            "gen-check",
            "gen-check-time",
            "pins",
            "toolchain-files",
            "runner-files",
            "session",
            "seal",
        )
    }
    root = opt(args, "--root") if "--root" in args else SEALED_ROOT
    record = opt(args, "--record") if "--record" in args else RECORD
    head = subprocess.run(
        ["git", "-C", str(lean), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    if head.returncode != 0 or not re.fullmatch(r"[0-9a-f]{40}", head.stdout.strip()):
        fail(f"{lean} has no git HEAD")
    check = names["check-final"]
    r = read_json(check, "check-final's result")
    if r.get("ok") is not True or r.get("command") != "check-final":
        fail(f"{check} is not a passing check-final result")
    mods = modules_of(r, check)
    final_mod = f"{NAME}.Final"
    if final_mod not in mods or STATEMENT_MOD not in mods:
        fail(f"check-final's closure does not hold {final_mod} and {STATEMENT_MOD}")
    seal_sha = opt(args, "--seal-sha")
    s = load_seal(names["seal"], seal_sha, root)
    want = {m: f"{root}/{k}" for m, k in s["modules"].items()}
    if mods != want:
        diff = sorted(set(mods.items()) ^ set(want.items()))
        fail(
            f"check-final did not read the sealed snapshot ({len(diff)}): "
            + "; ".join(f"{m} at {p}" for m, p in diff[:10])
        )
    tcl = toolchain_files(names["toolchain-files"], record)
    if bad := toolchain_problems(s, tcl):
        fail(
            f"the snapshot's toolchain modules are not the recorded toolchain's: {bad[:5]}"
        )
    session = read_json(names["session"], "the session record")
    certify_sha = opt(args, "--certify-sha")
    if (
        session.get("seal_sha256") != seal_sha
        or session.get("certify_sha256") != certify_sha
        or session.get("root") != os.path.dirname(root)
    ):
        fail(f"{names['session']} is not this seal's and certify's session")
    pins = read_pins(names["pins"], opt(args, "--pins-sha"))
    runtime = runtime_of(names["fresh"])
    try:
        statement = names["statement"].read_text()
        m = re.fullmatch(
            r"checked \S+: (\d+) runtime bytes\n", names["gen-check"].read_text()
        )
        if not m or int(m[1]) != len(runtime) or not passed(names["gen-check-time"]):
            fail(
                f"gen.py --check did not accept the checkout's generation ({names['gen-check']})"
            )
        if names["bind"].read_text() != bind_source(runtime, statement):
            fail(
                f"{names['bind']} does not bind the fresh emit's bytes and the generated statement"
            )
        if names["claim"].read_text() != claim_source(runtime, statement, pins):
            fail(
                f"{names['claim']} is not the claim of the generated statement and the pins"
            )
        if names["claim-env"].read_text() != claim_env_source(runtime, statement, pins):
            fail(f"{names['claim-env']} does not list the claim's environment")
        for k in ("bind-time", "claim-time", "claim-env-time"):
            if not passed(names[k]):
                fail(f"the {k[:-5]} did not pass ({names[k]})")
    except OSError as e:
        fail(f"the binding is incomplete: {e}")
    b = lines_of(names["bind-log"], ("module", "claim", "stage"))
    c = lines_of(names["claim-log"], ("env", "claim", "stage"))
    ce = lines_of(names["claim-env-log"], ("env",))
    if not c["env"] or c["env"] != ce["env"]:
        fail("the claim's environment is not the one listed and pinned before it ran")
    if not b["claim"] or b["claim"] != c["claim"] or b["stage"] != c["stage"]:
        fail(
            "the checked claim is not the claim elaborated from the pinned modules alone"
        )
    if STATEMENT_MOD not in b["module"]:
        fail(f"the checked claim reaches no constant of {STATEMENT_MOD}")
    used = dict.fromkeys([x for x in b["module"] if x != STATEMENT_MOD] + c["env"])
    bad = shadow_problems(s, tcl) + pinned_problems(used, s, pins, tcl)
    if bad:
        fail(
            f"the claim rests on modules that are not pinned ({len(bad)}): "
            + "; ".join(bad[:10])
        )
    inputs = [str(lean / f) for f in INPUTS] + sorted(
        str(p) for p in (lean / "Certified" / NAME).glob("*.lean")
    )
    files = {}
    for f in inputs:
        if not os.path.isfile(f):
            fail(f"input {f} is missing")
        files[f] = digest(f)
    solar = real(opt(args, "--solar"))
    solar_sha = digest(solar)
    flat_sha = files[str(lean / FLAT)]
    # The session compiled its own sealed copies of solar and the flattened port: they must be
    # this run's.
    if session.get("solar_sha256") != solar_sha:
        fail(f"{names['session']} did not compile with {solar} (SHA-256 {solar_sha})")
    if session.get("flat_sha256") != flat_sha:
        fail(f"{names['session']} did not compile the checkout's {FLAT} ({flat_sha})")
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
            "runtime_sha256": hashlib.sha256(runtime).hexdigest(),
            "runtime_len": len(runtime),
        },
        "source": {"path": FLAT, "sha256": flat_sha},
        "check_final": {"message": r.get("message", "")},
        "claim": {
            "modules": len(b["module"]),
            "constants": len(b["claim"]),
            "env": len(c["env"]),
        },
        "outputs": {p.name: digest(p) for p in names.values()},
        "seal": {
            "path": session["seal"],
            "sha256": seal_sha,
            "snapshot": s["snapshot"],
        },
        "root": root,
        "pins_sha256": opt(args, "--pins-sha"),
        "tools": {
            "certify": {"path": session["certify"], "sha256": certify_sha},
            "solar": {"path": solar, "sha256": solar_sha},
        },
        "toolchain": session["toolchain"],
        "toolchain_list_sha256": session["toolchain_list_sha256"],
        "files": files,
        "modules": mods,
    }
    body = (json.dumps(plan, indent=1, sort_keys=True) + "\n").encode()
    print(write_once(run_json, body, "a run manifest"))


def flags(args, n, names, usage):
    """ARGS: N positional arguments, then pairs --NAME VALUE with NAME among NAMES."""
    rest = args[n:]
    if (
        len(args) < n
        or len(rest) % 2
        or any(rest[i] not in [f"--{x}" for x in names] for i in range(0, len(rest), 2))
    ):
        fail(f"usage: {usage}")
    return args[:n], {rest[i][2:]: rest[i + 1] for i in range(0, len(rest), 2)}


def verify(args):
    (run_json, sha), f = flags(
        args,
        2,
        ("root", "record"),
        "plan.py verify RUN_JSON SHA256 [--root DIR] [--record FILE]",
    )
    args = [run_json, sha]
    plan = load(run_json, sha)
    here = os.path.dirname(real(args[0]))
    recorded = {os.path.join(here, n): v for n, v in plan["outputs"].items()}
    recorded.update(plan["files"])
    for t in plan["tools"].values():
        recorded[t["path"]] = t["sha256"]
    bad = []
    for p, want in sorted(recorded.items()):
        if not os.path.isfile(p):
            bad.append(f"{p} is missing")
        elif digest(p) != want:
            bad.append(f"{p} changed")
    root = f.get("root")
    s = load(plan["seal"]["path"], plan["seal"]["sha256"], SEAL_SCHEMA, "seal")
    bad += [f"snapshot: {x}" for x in seal_problems(s, root)]
    if {m: f"{plan['root']}/{k}" for m, k in s["modules"].items()} != plan["modules"]:
        bad.append("the seal's modules are not the run's")
    if (
        plan["toolchain_list_sha256"]
        != pathlib.Path(f.get("record", RECORD)).read_text().strip()
    ):
        bad.append("the run's toolchain is not the one toolchain.sha256 records")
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
        "toolchain": (tc, TC_ROOT),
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
        "claim": claim,
        "claim-env": claim_env,
        "preflight": preflight,
        "pinned": pinned,
        "pins": pins_cmd,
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
