#!/usr/bin/env python3
"""The run manifest of an erc20_any run: the resolved artifacts check-final accepted, which the
kernel replay and the negatives consume instead of the checkout.

    plan.py seal OUT --closure LISTING --toolchain DIR
    plan.py sealed SEAL_JSON SHA256
    plan.py bind FRESH_JSON
    plan.py write LEAN_DIR OUT --fresh FRESH_JSON --check-final CHECK_JSON --certify BIN
                  --solar BIN --toolchain DIR --seal SEAL_JSON --seal-sha SHA256
                  --bind BIND_LEAN --bind-log LOG --bind-time TIME
    plan.py verify RUN_JSON SHA256
    plan.py field RUN_JSON SHA256 KEY
    plan.py closure RUN_JSON SHA256 CLOSURE_JSON
    plan.py receipt RUN_JSON SHA256 RECEIPT_JSON
    plan.py digest RUN_JSON SHA256 PATH

seal copies the import closure of the final module, as a module listing (certify check-final
--closure, run after the build) resolved it, into OUT/snapshot: each module's .olean with its
.olean.private, .olean.server, .ilean, .ir and .ir.sig (those that exist; the absent ones are
recorded), the toolchain's modules under OUT/snapshot/sys/lib/lean and every other module under
OUT/snapshot/lib, each at its module path. It hashes the copies, makes the snapshot read-only and
writes OUT/seal.json, read-only and never replaced, with each module's olean in the snapshot and
each file's SHA-256, and prints its SHA-256 (also OUT/seal.json.sha256). It refuses an OUT that
already holds a snapshot. Every later step (check-final, the binding of the bytes, the closure
listing, the kernel replay and the negative cases) imports from the snapshot alone, with
LEAN_PATH set to OUT/snapshot/lib and OUT/snapshot/sys/lib/lean and LEAN_SYSROOT to
OUT/snapshot/sys (sealed.sh), so they read the same modules whatever the checkout's .lake holds.
sealed refuses unless the snapshot is exactly the sealed files: none extra or missing, none
changed, no symlink and nothing writable.

bind prints the Lean source that binds the snapshot's runtimeBytes to the fresh emit's runtime
bytes, a decide +kernel equation that imports only the statement module.

write records, after a passing check-final, OUT/run.json: the checkout and its HEAD, the replay's
module, theorem and statement, the fresh emit and its runtime bytes, check-final's result, the
certify and solar executables, the toolchain and the SHA-256 of its file list (as
toolchain_digest.sh computes it), the seal, the binding of the bytes, the digest of every input
file of the generation (the generated modules, the proof, the flattened port and its imported
AST, the stage export and its options, the lakefile and lake manifest), and every module of the
final theorem's closure. It refuses unless the seal holds, check-final read every module from the
snapshot and no other, the binding is the fresh emit's and passed (exit 0, nothing printed), and
writes the manifest read-only, never replacing one, and prints its SHA-256 (also
OUT/run.json.sha256).

verify refuses unless RUN_JSON has SHA256, every recorded file still has its digest, the seal
holds and the toolchain still has its file list. field prints one value (a dotted KEY) of the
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
import shutil
import stat
import subprocess
import sys

NAME = "erc20_any"
SCHEMA = "erc20_any-run/2"
SEAL_SCHEMA = "erc20_any-seal/1"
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
    snap.mkdir(parents=True)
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
            dst = snap / key
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(base + ext, dst)
            files[key] = digest(dst)
        if f"{root}/{rel}.olean" not in files:
            fail(f"the olean of {m} ({p}) is missing")
        rows[m] = str(snap / f"{root}/{rel}.olean")
    for d, dirs, fs in os.walk(snap, topdown=False):
        for n in fs:
            os.chmod(os.path.join(d, n), 0o444)
        os.chmod(d, 0o555)
    body = {
        "schema": SEAL_SCHEMA,
        "snapshot": str(snap),
        "lib": str(snap / "lib"),
        "sys": str(snap / "sys"),
        "toolchain": tclib[: -len("/lib/lean/")],
        "modules": rows,
        "files": files,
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
    seen = set()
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
    bad += [f"{rel} is missing" for rel in s["files"] if rel not in seen]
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


def bind_source(runtime):
    nums = [str(b) for b in runtime]
    rows = [", ".join(nums[i : i + 24]) for i in range(0, len(nums), 24)]
    return (
        f"import {NAME}.Statement\n\n"
        "set_option maxRecDepth 100000 in\n"
        f"example : Certified.{NAME}.Final.runtimeBytes =\n"
        "    [" + ",\n     ".join(rows) + "] := by\n"
        "  decide +kernel\n"
    )


def bind(args):
    if len(args) != 1:
        fail("usage: plan.py bind FRESH_JSON")
    sys.stdout.write(bind_source(runtime_of(args[0])))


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
    try:
        if pathlib.Path(bind_lean).read_text() != bind_source(runtime):
            fail(f"{bind_lean} does not bind the fresh emit's runtime bytes")
        if pathlib.Path(bind_log).read_bytes():
            fail(f"the binding of the bytes printed something ({bind_log})")
        if not re.search(
            r"^\s*Exit status: 0$", pathlib.Path(bind_time).read_text(), re.MULTILINE
        ):
            fail(f"the binding of the bytes did not pass ({bind_time})")
    except OSError as e:
        fail(f"the binding of the bytes is incomplete: {e}")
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
    b = plan["bind"]
    recorded[b["path"]] = b["sha256"]
    recorded[b["log"]] = b["log_sha256"]
    recorded[b["time"]] = b["time_sha256"]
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
