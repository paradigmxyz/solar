#!/usr/bin/env python3
"""The run manifest of an erc20_any run: the resolved artifacts check-final accepted, which the
kernel replay and the negatives consume instead of the checkout.

    plan.py write LEAN_DIR OUT --fresh FRESH_JSON --check-final CHECK_JSON --certify BIN
                  --solar BIN --toolchain DIR
    plan.py verify RUN_JSON SHA256
    plan.py field RUN_JSON SHA256 KEY
    plan.py closure RUN_JSON SHA256 CLOSURE_JSON
    plan.py receipt RUN_JSON SHA256 RECEIPT_JSON
    plan.py digest RUN_JSON SHA256 PATH

write records, after a passing check-final, OUT/run.json: the checkout and its HEAD, the replay's
module, theorem and statement, the fresh emit and its runtime bytes, check-final's result, the
certify and solar executables, the toolchain, the digest of every input file of the generation
(the generated modules, the proof, the flattened port and its imported AST, the stage export and
its options, the lakefile and lake manifest), and every module of the final theorem's closure as
check-final resolved it, with the SHA-256 of its .olean and of each .olean.private and
.olean.server beside it (and which of those are absent). It refuses to replace an existing
manifest, writes it read-only and prints its SHA-256 (also OUT/run.json.sha256).

verify refuses unless RUN_JSON has SHA256 and every recorded file still has its digest, no absent
.olean variant has appeared, and no module's olean is missing. field prints one value (a dotted
KEY) of the manifest with SHA256. closure refuses unless a module listing (check-final --closure) resolves exactly the
manifest's modules to the same oleans. receipt refuses unless a replay receipt (certify replay
--receipt) replayed the manifest's theorem and statement with the manifest's certify executable and
toolchain, every constant of the closure accounted for and no sorry. digest prints the recorded
SHA-256 of an input file (PATH relative to the checkout).
"""

import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys

NAME = "erc20_any"
SCHEMA = "erc20_any-run/1"
VARIANTS = ("", ".private", ".server")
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
        fail(f"write needs {flag}")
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
    runtime = runtime_of(fresh)
    inputs = [str(lean / f) for f in INPUTS] + sorted(
        str(p) for p in (lean / "Certified" / NAME).glob("*.lean")
    )
    files, oleans, absent = {}, {}, []
    for f in inputs:
        if not os.path.isfile(f):
            fail(f"input {f} is missing")
        files[f] = digest(f)
    for m, p in sorted(mods.items()):
        if not os.path.isfile(p):
            fail(f"the olean of {m} ({p}) is missing")
        for v in VARIANTS:
            if os.path.isfile(p + v):
                oleans[p + v] = digest(p + v)
            else:
                absent.append(p + v)
    tools = {}
    for k in ("certify", "solar"):
        p = real(opt(args, f"--{k}"))
        tools[k] = {"path": p, "sha256": digest(p)}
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
        "tools": tools,
        "toolchain": real(opt(args, "--toolchain")),
        "files": files,
        "modules": mods,
        "oleans": oleans,
        "absent": absent,
    }
    body = (json.dumps(plan, indent=1, sort_keys=True) + "\n").encode()
    tmp = out / f".run.json.{os.getpid()}"
    with open(tmp, "xb") as f:
        f.write(body)
        f.flush()
        os.fsync(f.fileno())
    os.chmod(tmp, 0o444)
    try:
        os.link(tmp, run_json)
    except FileExistsError:
        fail(f"{run_json} exists: a run manifest is never replaced")
    finally:
        os.unlink(tmp)
    sha = hashlib.sha256(body).hexdigest()
    (out / "run.json.sha256").write_text(f"{sha}  run.json\n")
    os.chmod(out / "run.json.sha256", 0o444)
    print(sha)


def load(path, sha):
    if not re.fullmatch(r"[0-9a-f]{64}", sha or ""):
        fail("the run manifest's SHA-256 must be given (RUN_SHA256)")
    try:
        body = pathlib.Path(path).read_bytes()
    except OSError as e:
        fail(f"cannot read the run manifest: {e}")
    if hashlib.sha256(body).hexdigest() != sha:
        fail(f"{path} is not the run manifest with SHA-256 {sha}")
    plan = json.loads(body)
    if plan.get("schema") != SCHEMA:
        fail(f"{path} is not an {SCHEMA} manifest")
    return plan


def verify(args):
    if len(args) != 2:
        fail("usage: plan.py verify RUN_JSON SHA256")
    plan = load(*args)
    recorded = dict(plan["files"]) | dict(plan["oleans"])
    recorded[plan["fresh"]["path"]] = plan["fresh"]["sha256"]
    recorded[plan["check_final"]["path"]] = plan["check_final"]["sha256"]
    for t in plan["tools"].values():
        recorded[t["path"]] = t["sha256"]
    bad = []
    for p, want in sorted(recorded.items()):
        if not os.path.isfile(p):
            bad.append(f"{p} is missing")
        elif digest(p) != want:
            bad.append(f"{p} changed")
    bad += [f"{p} appeared" for p in plan["absent"] if os.path.lexists(p)]
    bad += [
        f"the olean of {m} is not recorded"
        for m, p in plan["modules"].items()
        if p not in plan["oleans"]
    ]
    if bad:
        fail(f"the checkout is not the run's ({len(bad)}): " + "; ".join(bad[:10]))
    print(f"verified {len(recorded)} files of {args[0]} ({args[1]})")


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
    print(f"closure: the run's {len(mods)} modules")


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
        "write": write,
        "verify": verify,
        "field": field,
        "closure": closure,
        "receipt": receipt,
        "digest": digest_of,
    }
    if len(sys.argv) < 2 or sys.argv[1] not in cmds:
        fail("usage: plan.py write|verify|field|closure|receipt|digest ...")
    cmds[sys.argv[1]](sys.argv[2:])


if __name__ == "__main__":
    main()
