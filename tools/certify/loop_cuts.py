"""Loop cut points for the generic driver (tools/certify/generic.py).

A source the envelope blocks on a loop goes through the steps below, for each function whose
loop solar-verify's manifest lists. None of them is a reason to pass: the run stays BLOCKED in
every case, and a step that fails leaves the function without a loop_cuts entry.

0. shape: a loop the source erasure (solidity-lean's `eraseLoopStmt`, or for a while loop
   `eraseWhile` through an invariant, step 3w) certainly does not cover is refused here by name,
   before any build (`loop_shapes`: do-while loops, nested loops,
   several loops in one function, break, continue, return, revert, require, logs, decrements,
   computed-slot writes, `++` on a narrow word, a condition other than `counter < bound`, and
   loops outside an external function's own body). The rest is decided by the erasure itself.

1. exporter: `solar-verify SOURCE --emit-loop-heads WORK/loops/loop-heads.json`, with z3 from
   SOLAR_VERIFY_Z3, then `--check-loop-heads` on the file it wrote. The manifest is an untrusted
   hint. The driver runs the pinned solar-verify (solar-verify.pin, heads_exporter), which writes
   the heads of every function and each failing function's status and failures: a loop function
   that solar-verify does not verify is blocked here on its own (failing_functions), and the
   other functions go on.
2. cut: loop_equiv.py writes the function's `Cut` from the manifest and the run's own
   `Stage0.lean`, exported by the run's solar with the run's options. The selector and argument
   count come from solc's AST of the source, never from the manifest. Exit 2 is a refusal.
3. obligations: in the run's clone of the solidity-lean base, a driver module written here runs
   the base's obligation generator (`GEN_MODULE`), which writes Data, V0..Vk and Obl under
   Certified/NAME/Loops/FN/. With no body summary (the default) it takes the erasure route: it
   erases the function's body with `eraseLoopStmt` at the statement fuel `LOOP_FUEL` and refuses
   a body outside the erasure's shape. lake then builds Obl, whose theorems the kernel checks:
   leaves, tree, seqs, valid and obl, and on the erasure route erased (the imported function's
   arity, erasure and tree: `GenObl.Erased`, whose `runs` is `bodyRuns_of_eraseLoop`) and same
   (the erased tree and the sequents' tree observe alike), the source and obligation premises of
   solidity-lean's `EraseLoopJoin.GeneratedTarget`. A base without `Cut.lean` or the generator
   blocks here, before any build.
3w. while route: a function whose one loop is a while loop (`while_functions`) skips GEN_MODULE's
   run: WHILE_MODULE's probe proposes the loop's data (the state at the loop, the body fuel and the
   exit words; the condition, guards and end at the header are the erasure's), the source
   invariant is the loop's @custom:invariant closed with the words the step leaves alone (when
   loop_infer.py's z3 screen accepts it), else loop_infer.py's discovery on the source loop, and
   the MIR invariant is loop_infer.py's discovery on the cut leaves against the tree of the
   source's own eraseWhile erasure. WHILE_MODULE's emit writes the modules (route
   "while-inferred"): Obl adds whileOf_eq, src_seqs and src_valid, the source premises of
   Verify.LoopSource.Invariant.Final.final_of_whileW.
4. record: loop_cuts[FN] = {loop_heads, cut, obligations, measure, route}, each file with its sha256.

Not done here: the published statement does not yet apply the join (`GeneratedTarget`) to the
run's backend stage, loop check and loop resources, so the run stays BLOCKED.
"""

import hashlib
import json
import os
import pathlib
import re
import shutil
import sys
import tempfile

import export_ns

HERE = pathlib.Path(__file__).resolve().parent

FORMAT = "solar-verify loop heads 1"
CUT_FILE = "Verify/LoopSource/Equiv/Cut.lean"
GEN_MODULE = "Verify.LoopSource.Equiv.GenObl"
GEN_FILE = GEN_MODULE.replace(".", "/") + ".lean"
GEN_FORMAT = "loop obligations 1"
# The discovered-invariant route (step 3b): when the generator finds no candidate set and measure
# whose sequents exist, loop_infer.py proposes an invariant for the leaves and the source's own
# erased tree, and this generator states the sequents over Verify.Phase3.Infer.allSeqsW.
INFER_MODULE = "Verify.Phase3.Route.GenInfer"
INFER_FILE = INFER_MODULE.replace(".", "/") + ".lean"
# The generator's refusals that the discovered-invariant route answers: no accepted measure (no
# candidate set of Inv.cands gives sequents with a measure), and a sequent with a traced
# counterexample, which is also what Inv.allSeqs gives an end that returns a loop word (haltGoals
# has no goal for a computed output word, so its sequent must be a contradiction). The route
# re-decides both: GenInfer refuses a candidate whose allSeqsW sequents a traced call refutes, and
# loop_infer.py reports a concrete run that ends differently from the erased tree as a refutation.
INFER_TRIGGERS = ("no accepted measure", "the source tree disagrees with the MIR")
# The while route (step 3w): a function whose one loop is a while loop is erased through an
# invariant (solidity-lean's Verify/LoopSource/Invariant: eraseWhile with the loop's data, checked by
# Invariant.check; the source loop's obligations Invariant.Obl as sequents, whileSeqs). This
# generator proposes the data, exports the source loop and the MIR leaves (with the tree of the
# source's own eraseWhile erasure) for loop_infer.py, and writes the obligation modules; the
# source invariant is the loop's @custom:invariant (closed with the words the step leaves alone)
# when it checks, else a discovered one.
WHILE_MODULE = "Verify.LoopSource.Invariant.GenWhile"
WHILE_FILE = WHILE_MODULE.replace(".", "/") + ".lean"
# The abstract-exit route (step 3a): a while loop the while route refuses (its exit words are no
# expression of the call's words, such as a sum's) is erased with its exit words left abstract
# (solidity-lean's Verify/LoopSource/Multi: the source's own exit valuation, srcExit). GenA probes
# the loop's data and fits the coupling of the source header to the MIR's on traced runs; the
# source invariant is the loop's @custom:invariant and the measure is read from its condition
# (abstract_measure); GenA.emit states the coupled and source sequents, the body's shape and the
# MIR side's facts by kernel_rfl, and FinalA.final_of_absV joins them.
ABS_MODULE = "Verify.LoopSource.Multi.GenA"
ABS_FILE = ABS_MODULE.replace(".", "/") + ".lean"
ROUTES = ("erasure", "summary", "erasure-inferred", "while-inferred", "while-abstract")
REFUSED = 2
# The loop cut hook's lake options: -R so the lakefile is elaborated with this -K, at the generated
# library's cap (generic.GEN_LEAN_MEMORY; Counter's Obl fails the kernel at 6000).
LAKE = ["lake", "-R", "-KleanMemory=12000"]
# The audit commands are solidity-lean's certify executable (Certify/Audit), run as
# [*LAKE, "exe", "certify", COMMAND, ...]; each prints one JSON object on stdout.


def certify_result(out):
    """The JSON object a certify command printed last on stdout, or {}."""
    for line in reversed(out.splitlines()):
        if line.startswith("{"):
            try:
                r = json.loads(line)
            except ValueError:
                return {}
            return r if isinstance(r, dict) else {}
    return {}


def certify_axioms(run, lake, lean_dir, env, root, modules):
    """None when `certify axioms ROOT MODULE...` passes on MODULES (dotted names under ROOT, already
    built in LEAN_DIR), else why not: every declaration of every module under ROOT they reach, used or
    not, depends only on propext, Classical.choice and Quot.sound, and none is an axiom declaration,
    unsafe, or has its code replaced (@[extern], @[implemented_by]). RUN(cmd, cwd=, env=) returns
    (rc, out, err); LAKE is the caller's lake prefix."""
    mods = sorted({m.replace("/", ".") for m in modules})
    if not mods:
        return None
    rc, out, err = run(
        [*lake, "exe", "certify", "axioms", root, *mods], cwd=lean_dir, env=env
    )
    r = certify_result(out)
    if rc == 0 and r.get("ok") is True:
        return None
    return "module axioms: " + (r.get("error") or (err + out).strip()[-300:])[:500]


# keep(label, output) -> (log name or None, tail): the driver's keeper of failed builds' logs
# (generic.keep_log), set by hook; None keeps none.
KEEP = None


def kept(label, out):
    return KEEP(label, out)[0] if KEEP else None


# The statement fuel the erasure route erases the body at: eraseLoopStmt needs 2^256 + 1 more for a
# loop than for its body, and Counter's body (three blocks around one loop) erases at 2^256 + 8. The
# published statement must name the same fuel.
LOOP_FUEL = "2 ^ 256 + 8"
# The generator splits the sequents' proofs over at most this many V modules.
V_FILES = 8
# A dotted Lean name: the module and constant a body summary names (GenObl.Summary).
LEAN_NAME = r"[A-Za-z_][A-Za-z0-9_']*(\.[A-Za-z_][A-Za-z0-9_']*)*"


class Stop(Exception):
    """A step that does not complete, and why: the function stays BLOCKED with no loop_cuts entry."""

    def __init__(self, step, why, log=None):
        super().__init__(f"{step}: {why}")
        self.step = step
        self.why = why
        self.log = log


def file_entry(p):
    p = pathlib.Path(p)
    return {"path": str(p), "sha256": hashlib.sha256(p.read_bytes()).hexdigest()}


def tail(text, n=300):
    return (text or "").strip()[-n:]


def loop_functions(manifest):
    """The names of the functions the manifest gives a loop, in its order. A name listed twice
    (an overload) is refused: loop_equiv.py and the ABI lookup both need one function per name."""
    if not isinstance(manifest, dict) or manifest.get("format") != FORMAT:
        fmt = manifest.get("format") if isinstance(manifest, dict) else None
        raise Stop("exporter", f"unknown manifest format {fmt!r}")
    names = [
        f["function"].split(".")[-1]
        for f in manifest.get("functions", [])
        if f.get("loops")
    ]
    dup = sorted({n for n in names if names.count(n) > 1})
    if dup:
        raise Stop("exporter", f"more than one function named {', '.join(dup)}")
    return names


def abi(ast, contract, fname):
    """The selector and argument count of CONTRACT's external function FNAME, read from solc's AST
    of the source unit (functionSelector and the parameter list), as generic.solc_ast returns it.
    It must name exactly one such function."""
    hits = [
        f
        for c in ast.get("nodes", [])
        if c.get("nodeType") == "ContractDefinition" and c.get("name") == contract
        for f in c.get("nodes", [])
        if f.get("nodeType") == "FunctionDefinition"
        and f.get("kind") == "function"
        and f.get("name") == fname
        and f.get("functionSelector")
    ]
    if len(hits) != 1:
        raise Stop(
            "abi",
            f"{fname}: {len(hits)} external functions of {contract} have this name, not one",
        )
    f = hits[0]
    return int(f["functionSelector"], 16), len(f["parameters"]["parameters"])


# loop_equiv.py's namespace of the certificate it writes, which the hook gives each function its own
# (cut_namespace): a contract with several loop functions imports every function's Cut module in one
# environment (loop_final.py's parts statement), so one fixed name would collide.
CUT_NS = "Verify.LoopSource.Equiv.Generated"


def cut_namespace(name, fname):
    """The namespace of FNAME's cut certificate in the run NAME."""
    return f"Certified.{name}.Loops.{fname}.CutCert"


def retarget_cut(path, name, fname):
    """Move loop_equiv.py's certificate at PATH into FNAME's own namespace (cut_namespace). The
    certificate is untrusted data; only its name changes."""
    text = pathlib.Path(path).read_text()
    old = (f"namespace {CUT_NS}\n", f"end {CUT_NS}\n")
    if any(text.count(o) != 1 for o in old):
        raise Stop("cut", f"loop_equiv.py's certificate is not in namespace {CUT_NS}")
    ns = cut_namespace(name, fname)
    text = text.replace(old[0], f"namespace {ns}\n").replace(old[1], f"end {ns}\n")
    pathlib.Path(path).write_text(text)


def gen_driver(name, contract, fname, sel, nargs, summary=None):
    """The module that runs the base's obligation generator for FNAME in the run's clone.

    The generator's interface (GEN_MODULE): `run (cfg : Config) : IO UInt32` writes the modules
    `<pre>Data`, `<pre>V0`..`<pre>Vk` and `<pre>Obl` under `cfg.root`. It exits 0 after printing
    one JSON line `{"format": GEN_FORMAT, "route": ..., "modules": [...], "measure": "..."}`,
    and exits REFUSED, with the reason on stderr, when cut.check, the source tree or allSeqs is
    none or no measure is found, or when the body is outside the erasure's shape (or a given
    summary does not match the imported function).

    With no SUMMARY (the default) the driver passes `summary? := none` and the generator takes
    the erasure route: `eraseLoopStmt` of the imported function's body at `fuel := LOOP_FUEL`.
    SUMMARY, when given, is (module, constant): a `GenObl.Summary` of FNAME's body (its `Br` and
    the storage-field and function shape it was proved for). The generator checks its shape
    against this run's imported contract and the generated modules prove that by `kernel_rfl`, so
    a summary for another function or source is refused."""
    pre = f"{name}/Loops/{fname}/"
    imports = gen_imports(name, contract, fname, summary)
    checked = (
        "SolidCore.Solidity.TypeCheck.CheckedInput.contract "
        f'Certified.{name}.Src.importedSourceUnit "{contract}"'
    )
    lines = [f"import {GEN_MODULE}", *(f"import {m}" for m in imports), ""]
    lines += [
        f"/-! Generated by solar's tools/certify/loop_cuts.py for `{fname}`; do not edit. -/",
        "",
        "def main : IO UInt32 :=",
        f"  {GEN_MODULE}.run",
        f"    {{ stage0 := {export_ns.of_run(name, contract)}.stage0",
        f'      stage0Name := "{export_ns.of_run(name, contract)}.stage0"',
        f"      cut := {cut_namespace(name, fname)}.cut",
        f'      cutName := "{cut_namespace(name, fname)}.cut"',
        f"      contract? := {checked}",
        f"      contractName := {json.dumps(checked)}",
        f"      sel := {sel:#010x}",
        f"      nargs := {nargs}",
        f"      imports := [{', '.join(json.dumps(m) for m in imports)}]",
        f"      pre := {json.dumps(pre)}",
        f'      ns := "Certified.{name}.Loops.{fname}"',
        '      root := "Certified"',
        f"      files := {V_FILES}",
        f"      fuel := {LOOP_FUEL}",
        f"      summary? := {'none' if summary is None else 'some ' + summary[1]} }}",
    ]
    return "\n".join(lines) + "\n"


def gen_imports(name, contract, fname, summary=None):
    """The modules Gen.lean imports besides the generator: the run's Stage0, the cut, the source,
    and the summary's module when one is given."""
    imports = [
        f"{name}.gen.{contract}.Stage0",
        f"{name}.Loops.{fname}.Cut",
        f"{name}.Source",
    ]
    if summary is not None:
        mod, const = summary
        if not (re.fullmatch(LEAN_NAME, mod) and re.fullmatch(LEAN_NAME, const)):
            raise Stop(
                "obligations",
                f"the body summary {summary!r} is not a Lean module and constant",
            )
        imports.append(mod)
    return imports


def gen_result(out):
    """The generator's JSON line: its modules (stems relative to Certified/), its measure and its
    route ("erasure" or "summary"; a generator that prints none is the summary-only one)."""
    lines = [l for l in out.splitlines() if l.strip().startswith("{")]
    if not lines:
        raise Stop("obligations", "the generator printed no result line")
    try:
        j = json.loads(lines[-1])
    except ValueError as e:
        raise Stop(
            "obligations", f"the generator's result line is not JSON: {e}"
        ) from None
    mods, measure = j.get("modules"), j.get("measure")
    if (
        j.get("format") != GEN_FORMAT
        or not isinstance(mods, list)
        or not all(isinstance(m, str) for m in mods)
        or not isinstance(measure, str)
        or not measure
    ):
        raise Stop(
            "obligations",
            f"the generator's result line is malformed: {lines[-1][:200]}",
        )
    route = j.get("route", "summary")
    if route not in ROUTES:
        raise Stop("obligations", f"the generator names an unknown route {route!r}")
    return mods, measure, route


def heads_exporter(verify):
    """The solar-verify whose --emit-loop-heads writes the manifest, for the driver: the pinned one
    (solar-verify.pin's binary, when it is the pinned SHA-256), which writes the heads of every
    function it verified and reports each function that fails in the manifest (its status and
    failures) rather than exiting 1; the run's VERIFY() when the pin is unusable, with which any
    failing spec in the file stops step 1. The manifest is an untrusted hint either way
    (loop_equiv.py reads only how many loops a function has)."""
    try:
        pin = json.loads((HERE / "solar-verify.pin").read_text())
        exe = HERE.parent.parent / pin["binary"]
        if (
            exe.is_file()
            and hashlib.sha256(exe.read_bytes()).hexdigest() == pin["sha256"]
        ):
            return exe
    except OSError, ValueError, KeyError, TypeError:
        pass
    return verify()


def failing_functions(manifest):
    """{function name: why} for the manifest's functions whose verification did not succeed (status
    other than verified), with the failures solar-verify reported for each."""
    out = {}
    for f in manifest.get("functions", []):
        if f.get("status") != "verified":
            fails = "; ".join(str(x) for x in f.get("failures") or [])
            out[f["function"].split(".")[-1]] = (
                f"solar-verify reports {f.get('status')}"
                + (f": {fails}" if fails else "")
            )
    return out


def exporter(run, verify, z3, src, out):
    """Step 1: the manifest, written and then re-derived by solar-verify."""
    if not z3:
        raise Stop("exporter", "SOLAR_VERIFY_Z3 is not set")
    env = dict(os.environ, SOLAR_VERIFY_Z3=z3)
    rc, _, err = run([str(verify), str(src), "--emit-loop-heads", str(out)], env=env)
    if rc != 0 or not out.is_file():
        raise Stop(
            "exporter", f"solar-verify --emit-loop-heads exits {rc}: {tail(err)}"
        )
    rc, _, err = run([str(verify), str(src), "--check-loop-heads", str(out)], env=env)
    if rc != 0:
        raise Stop(
            "exporter",
            f"solar-verify --check-loop-heads rejects the manifest: {tail(err)}",
        )
    try:
        return json.loads(out.read_text())
    except ValueError as e:
        raise Stop("exporter", f"the manifest is not JSON: {e}") from None


def cut(run, heads, stage0, fname, sel, nargs, out):
    """Step 2: loop_equiv.py's certificate for FNAME at OUT."""
    rc, _, err = run(
        [
            sys.executable,
            "-I",
            str(HERE / "loop_equiv.py"),
            str(heads),
            str(stage0),
            fname,
            f"{sel:#010x}",
            str(nargs),
            str(out),
        ]
    )
    if rc == REFUSED:
        raise Stop("cut", f"loop_equiv.py refuses: {tail(err)}")
    if rc != 0 or not out.is_file():
        raise Stop("cut", f"loop_equiv.py exits {rc}: {tail(err)}")


def obligations(
    run,
    lake_env,
    lean_dir,
    name,
    contract,
    fname,
    sel,
    nargs,
    cut_file,
    stage0,
    summary=None,
    annotations=None,
    loop=None,
):
    """Step 3 for FNAME in the prepared clone LEAN_DIR: the obligation files, the measure and the
    generator's route. ANNOTATIONS, when not None, puts FNAME on the while route (step 3w), with
    its loop's @custom:invariant texts; LOOP (its while loop's AST node) lets a refusal of the
    while route fall back to the abstract-exit route (step 3a)."""
    for f in (CUT_FILE, GEN_FILE):
        if not (lean_dir / f).is_file():
            raise Stop("obligations", f"the solidity-lean base has no {f}")
    d = lean_dir / "Certified" / name
    g = d / "gen" / contract
    g.mkdir(parents=True, exist_ok=True)
    if not (g / "Stage0.lean").exists():
        shutil.copy(stage0, g / "Stage0.lean")
    fd = d / "Loops" / fname
    fd.mkdir(parents=True, exist_ok=True)
    shutil.copy(cut_file, fd / "Cut.lean")
    (fd / "Gen.lean").write_text(gen_driver(name, contract, fname, sel, nargs, summary))
    # lake env lean runs Gen.lean against built imports only, so build them first.
    deps = [GEN_MODULE, *gen_imports(name, contract, fname, summary)]
    rc, out, err = run([*LAKE, "build", *deps], cwd=lean_dir, env=lake_env)
    if rc != 0:
        raise Stop(
            "obligations",
            f"lake cannot build the generator's imports: {tail(out + err)}",
            kept(f"{name}.Loops.{fname}.GenImports", out + err),
        )
    if annotations is not None and summary is None:
        if not (lean_dir / WHILE_FILE).is_file():
            raise Stop(
                "obligations",
                f"the solidity-lean base has no {WHILE_FILE} for the while route",
            )
        rc2, out2, err2 = run(
            [*LAKE, "build", WHILE_MODULE], cwd=lean_dir, env=lake_env
        )
        if rc2 != 0:
            raise Stop(
                "obligations",
                f"lake cannot build {WHILE_MODULE}: {tail(out2 + err2)}",
                kept(f"{name}.Loops.{fname}.GenWhile", out2 + err2),
            )

        def lean_run(f):
            return run(
                [*LAKE, "env", "lean", "--run", str(f)], cwd=lean_dir, env=lake_env
            )

        try:
            w = while_route(
                run,
                lean_run,
                fd,
                name,
                contract,
                fname,
                sel,
                nargs,
                z3=lake_env.get("SOLAR_VERIFY_Z3") if lake_env else None,
                annotations=annotations,
            )
        except Stop as s:
            if s.step != "while" or loop is None:
                raise
            if not (lean_dir / ABS_FILE).is_file():
                raise Stop(
                    "while",
                    f"{s.why}; the solidity-lean base has no {ABS_FILE} for the abstract-exit route",
                ) from None
            rc3, out3, err3 = run(
                [*LAKE, "build", ABS_MODULE], cwd=lean_dir, env=lake_env
            )
            if rc3 != 0:
                raise Stop(
                    "while",
                    f"{s.why}; lake cannot build {ABS_MODULE}: {tail(out3 + err3)}",
                    kept(f"{name}.Loops.{fname}.GenA", out3 + err3),
                ) from None
            try:
                w = abstract_route(
                    lean_run, fd, name, contract, fname, sel, nargs, annotations, loop
                )
            except Stop as s2:
                raise Stop(
                    "while", f"{s.why}; the abstract-exit route refuses: {s2.why}"
                ) from None
        rc, out, err = 0, w["out"], ""
        (fd / "while-route.json").write_text(
            json.dumps({k: v for k, v in w.items() if k != "out"})
        )
    else:
        rc, out, err = run(
            [*LAKE, "env", "lean", "--run", str(fd / "Gen.lean")],
            cwd=lean_dir,
            env=lake_env,
        )
    inferred = None
    if rc == REFUSED and summary is None and any(t in err for t in INFER_TRIGGERS):
        if not (lean_dir / INFER_FILE).is_file():
            raise Stop(
                "obligations",
                f"the generator refuses: {tail(err)}; the solidity-lean base has no {INFER_FILE} "
                "for the discovered-invariant route",
                kept(f"{name}.Loops.{fname}.Gen", out + err),
            )
        rc2, out2, err2 = run(
            [*LAKE, "build", INFER_MODULE], cwd=lean_dir, env=lake_env
        )
        if rc2 != 0:
            raise Stop(
                "obligations",
                f"lake cannot build {INFER_MODULE}: {tail(out2 + err2)}",
                kept(f"{name}.Loops.{fname}.GenInfer", out2 + err2),
            )
        inferred = infer(
            run,
            lambda f: run(
                [*LAKE, "env", "lean", "--run", str(f)], cwd=lean_dir, env=lake_env
            ),
            fd,
            name,
            contract,
            fname,
            sel,
            nargs,
            z3=lake_env.get("SOLAR_VERIFY_Z3") if lake_env else None,
            why=tail(err),
        )
        out, rc = inferred["out"], 0
    if rc == REFUSED:
        raise Stop(
            "obligations",
            f"the generator refuses: {tail(err)}",
            kept(f"{name}.Loops.{fname}.Gen", out + err),
        )
    if rc != 0:
        raise Stop(
            "obligations",
            f"the generator exits {rc}: {tail(err or out)}",
            kept(f"{name}.Loops.{fname}.Gen", out + err),
        )
    mods, measure, route = gen_result(out)
    obl = f"{name}/Loops/{fname}/Obl"
    if obl not in mods:
        raise Stop("obligations", f"the generator wrote no {obl}")
    files = [lean_dir / "Certified" / f"{m}.lean" for m in mods]
    missing = [str(f) for f in files if not f.is_file()]
    if missing:
        raise Stop("obligations", f"the generator did not write {', '.join(missing)}")
    rc, out, err = run(
        [*LAKE, "build", obl.replace("/", ".")],
        cwd=lean_dir,
        env=lake_env,
    )
    if rc != 0:
        raise Stop(
            "obligations",
            f"lake cannot build {obl}: {tail(out + err)}",
            kept(f"{name}.Loops.{fname}.Obl", out + err),
        )
    # Every declaration of the obligations and the generated modules they reach, used or not.
    why = certify_axioms(run, LAKE, lean_dir, lake_env, name, [obl])
    if why is not None:
        raise Stop("obligations", f"{obl}: {why}")
    return files, measure, route


def hook(
    *,
    run,
    solar,
    verify,
    z3,
    src,
    ast,
    contract,
    name,
    work,
    stages,
    lean_dir,
    lake_env,
    log,
    summary=lambda fname: None,
    shape=lambda fname: None,
    keep=None,
    heads_verify=None,
):
    """Steps 1 to 4 for every loop function of SRC. SOLAR and VERIFY return the run's solar and
    solar-verify (HEADS_VERIFY, when given, the one step 1 runs: heads_exporter), STAGES(solar, tmp) exports the run's stages to tmp/gen, LEAN_DIR() returns the
    prepared clone and LAKE_ENV(clone) its build environment; each may raise Stop. Returns
    (loop_heads, loop_cuts, blocked): loop_cuts only for the functions every step completed for,
    blocked for the rest, keyed by function ("*" when no function was reached), each
    {"step", "why"}. SUMMARY(fname) gives FNAME's body summary (module, constant) for gen_driver,
    or None: the erasure route. SHAPE(fname) gives the reason FNAME's loop is outside the
    erasure's shape (`loop_shapes`), or None; a reason blocks FNAME at step "shape" before any
    export or build."""
    global KEEP
    KEEP = keep
    loops = pathlib.Path(work) / "loops"
    loops.mkdir(parents=True, exist_ok=True)
    heads_file = loops / "loop-heads.json"
    cuts, blocked, heads = {}, {}, None
    try:
        manifest = exporter(run, (heads_verify or verify)(), z3, src, heads_file)
        heads = dict(file_entry(heads_file), checked=True)
        names = loop_functions(manifest)
        failing = failing_functions(manifest)
        if failing:
            heads["failing"] = failing
        if not names:
            raise Stop("exporter", "the manifest gives no function a loop")
    except Stop as s:
        return heads, cuts, {"*": {"step": s.step, "why": s.why}}
    except (OSError, ValueError, KeyError, TypeError) as e:
        return (
            heads,
            cuts,
            {"*": {"step": "internal", "why": f"{type(e).__name__}: {e}"}},
        )
    log(f"loop heads: {heads['sha256']}; loop functions {', '.join(names)}")
    whiles = while_functions(ast, contract)
    try:
        src_bytes = pathlib.Path(src).read_bytes()
    except OSError:
        src_bytes = b""
    stage0, clone = None, None
    for fname, why in failing.items():
        if fname not in names:
            log(f"loop heads: {fname} (no loop): {why}")
    for fname in names:
        try:
            if fname in failing:
                # Each function's verification is reported on its own: one that fails blocks only itself.
                raise Stop("exporter", failing[fname])
            if (why := shape(fname)) is not None:
                raise Stop("shape", why)
            sel, nargs = abi(ast, contract, fname)
            if stage0 is None:
                tmp = pathlib.Path(tempfile.mkdtemp(dir=loops, prefix="export-"))
                _, err = stages(solar(), tmp)
                if not (tmp / "gen" / contract / "Stage0.lean").is_file():
                    raise Stop(
                        "cut",
                        f"solar exported no Stage0.lean for {contract}: {tail(err)}",
                    )
                stage0 = tmp / "gen" / contract / "Stage0.lean"
            cut_file = loops / f"LoopCut.{fname}.lean"
            cut(run, heads_file, stage0, fname, sel, nargs, cut_file)
            retarget_cut(cut_file, name, fname)
            if clone is None:
                clone = lean_dir()
            files, measure, route = obligations(
                run,
                lake_env(clone),
                clone,
                name,
                contract,
                fname,
                sel,
                nargs,
                cut_file,
                stage0,
                summary(fname),
                annotations=(
                    loop_annotations(src_bytes, whiles[fname])
                    if fname in whiles
                    else None
                ),
                loop=whiles.get(fname),
            )
            cuts[fname] = {
                "loop_heads": {"path": heads["path"], "sha256": heads["sha256"]},
                "cut": file_entry(cut_file),
                "obligations": [file_entry(f) for f in files],
                "measure": measure,
                "route": route,
            }
            wr = clone / "Certified" / name / "Loops" / fname / "while-route.json"
            if route in ("while-inferred", "while-abstract") and wr.is_file():
                cuts[fname]["while"] = json.loads(wr.read_text())
            log(
                f"loop cut {fname}: obligations built ({route} route); measure {measure}"
            )
        except Stop as s:
            blocked[fname] = {"step": s.step, "why": s.why}
            if s.log:
                blocked[fname]["log"] = s.log
            log(f"loop cut {fname}: BLOCKED at {s.step}: {s.why}")
        except (OSError, ValueError, KeyError, TypeError) as e:
            blocked[fname] = {"step": "internal", "why": f"{type(e).__name__}: {e}"}
            log(f"loop cut {fname}: BLOCKED: {type(e).__name__}: {e}")
    return heads, cuts, blocked


def reasons(cuts, blocked):
    """The run's extra BLOCKED reasons, one per function, whatever its steps reached."""
    out = [
        {
            "feature": "loop",
            "where": fname,
            "detail": (
                "loop cut and obligations checked on the erasure route (the source premises of "
                "EraseLoopJoin.GeneratedTarget: eraseLoopStmt, its tree, bodyRuns_of_eraseLoop)"
                if cuts[fname].get("route") == "erasure"
                else "loop cut and obligations checked on the erasure route with a discovered "
                "invariant (loop_infer.py over the erased tree; sequents Verify.Phase3.Infer.allSeqsW)"
                if cuts[fname].get("route") == "erasure-inferred"
                else "loop cut and obligations checked on the while route (eraseWhile with the loop's "
                "data, the source invariant's sequents whileSeqs, loop_infer.py's MIR invariant over "
                "the while erasure's tree; Verify.LoopSource.Invariant.Final.final_of_whileW's premises)"
                if cuts[fname].get("route") == "while-inferred"
                else "loop cut and obligations checked on the abstract-exit route (the source's own "
                "exit valuation, the loop's @custom:invariant and the measure of its condition, the "
                "coupled MIR leaves; Verify.LoopSource.Multi.GenA.final_of_absV's premises)"
                if cuts[fname].get("route") == "while-abstract"
                else "loop cut and obligations checked from a body summary"
            )
            + "; the published statement does not apply the join yet: the loop's statement is OPEN",
        }
        for fname in cuts
    ]
    out += [
        {
            "feature": "loop",
            "where": "" if fname == "*" else fname,
            "detail": f"loop cut: {b['step']}: {b['why']}",
        }
        for fname, b in blocked.items()
    ]
    return out


# --- the erasure's shape, read from solc's AST ------------------------------------------------

LOOPS = ("ForStatement", "WhileStatement", "DoWhileStatement")


def _walk(node):
    if isinstance(node, dict):
        yield node
        for v in node.values():
            yield from _walk(v)
    elif isinstance(node, list):
        for v in node:
            yield from _walk(v)


def _type(node):
    return (node.get("typeDescriptions") or {}).get("typeString") or ""


def _callee(node):
    e = node.get("expression") or {}
    return e.get("name") if e.get("nodeType") == "Identifier" else None


def _iteration_refusal(nodes, while_loop=False):
    """Why an iteration made of NODES (the body and the update) is certainly outside
    `eraseLoopStmt`'s counted loop, or None. Each refusal is a statement the erasure has no case
    for inside a loop: the iteration must end normally or with Panic(0x11), add one to the words it
    changes and write only constant slots. WHILE_LOOP: the body of a while loop (eraseWhile's step,
    which also takes `x--` of a local word and writes no storage)."""
    for top in nodes:
        for n in _walk(top):
            t = n.get("nodeType")
            if t in LOOPS:
                return "a nested loop: the erasure covers one loop, whose body has none"
            if t in ("Break", "Continue"):
                return f"{t.lower()} in the loop: an iteration must run to its end"
            if t == "Return":
                return "return in the loop: an iteration must run to its end"
            if t == "EmitStatement":
                return "the loop emits a log: an iteration may only add one to words"
            if t == "RevertStatement":
                return "revert in the loop: an iteration may only fail with Panic(0x11)"
            if t == "FunctionCall" and _callee(n) in ("require", "revert"):
                return f"{_callee(n)} in the loop: an iteration may only fail with Panic(0x11)"
            if t == "FunctionCall" and _callee(n) == "assert":
                return "assert in the loop: it fails with Panic(0x01), and an iteration may only fail with Panic(0x11)"
            if t == "UnaryOperation" and n.get("operator") == "delete":
                return "delete in the loop: an iteration may only add one to words"
            if t == "UnaryOperation" and n.get("operator") == "--" and not while_loop:
                return "a decrement in the loop: an iteration may only add one to words"
            if t == "UnaryOperation" and n.get("operator") == "--":
                sub = n.get("subExpression") or {}
                if sub.get("nodeType") != "Identifier" or _type(n) != "uint256":
                    return "`--` on something other than a uint256 local in the while loop: eraseWhile steps local words only"
            if t == "UnaryOperation" and n.get("operator") == "++":
                sub = n.get("subExpression") or {}
                if sub.get("nodeType") in ("IndexAccess", "MemberAccess"):
                    return "`++` on an indexed or member expression in the loop: the erasure steps locals and storage fields only"
                if _type(n) != "uint256":
                    return f"`++` on a {_type(n) or 'non-word'} in the loop: the erasure steps uint256 words only"
            if (
                t == "Assignment"
                and (n.get("leftHandSide") or {}).get("nodeType") == "IndexAccess"
            ):
                return "the loop writes a mapping or array element: an iteration may write constant slots only"
    return None


def _loop_refusal(loop, fn, count):
    """Why LOOP, in the function or modifier FN with COUNT loops, is certainly outside the erasure."""
    t = loop.get("nodeType")
    name = fn.get("name") or fn.get("kind") or "?"
    if fn.get("nodeType") == "ModifierDefinition":
        return f"a loop in modifier {name}: the erasure covers a loop in an external function's own body"
    kind = fn.get("kind")
    if kind in ("constructor", "fallback", "receive"):
        return f"a loop in the {kind}: the erasure covers a loop in an external function's own body"
    if fn.get("visibility") in ("internal", "private"):
        return f"a loop in {fn.get('visibility')} function {name}: the erasure covers a loop in an external function's own body, not in a callee"
    if t == "WhileStatement":
        # The while route (step 3w): eraseWhile takes x++, x-- and assignments of local words; the
        # body must end normally or with Panic(0x11) and write no storage.
        why = _iteration_refusal([loop.get("body")], while_loop=True)
        if why:
            return why
        if count > 1:
            return f"{count} loops in {name}: the cut certificate covers one loop per function"
        return None
    if t == "DoWhileStatement":
        return "a do-while loop: the erasure covers counted for loops only"
    nested = _iteration_refusal([loop.get("body"), loop.get("loopExpression")])
    if nested:
        return nested
    if count > 1:
        return (
            f"{count} loops in {name}: the cut certificate covers one loop per function"
        )
    c = loop.get("condition")
    if c is None:
        return "a for loop without a condition: the erasure needs `counter < bound`"
    if c.get("nodeType") != "BinaryOperation" or c.get("operator") != "<":
        op = (
            c.get("operator")
            if c.get("nodeType") == "BinaryOperation"
            else c.get("nodeType")
        )
        return f"the loop's condition is `{op}`, not `counter < bound`"
    if (c.get("leftExpression") or {}).get("nodeType") != "Identifier":
        return "the left side of the loop's condition is not a variable: the erasure needs `counter < bound`"
    return None


def loop_shapes(cdef):
    """Every loop of the contract definition CDEF (solc's AST) as (node, function, reason), where
    function is the name of the function or modifier holding it and reason why it is certainly
    outside the erasure's counted loop, or None when only the erasure (the generator, in the
    kernel) can tell. Never a reason to pass: a loop with no reason here can still be refused by
    the generator."""
    out = []
    for fn in cdef.get("nodes", []):
        if fn.get("nodeType") not in ("FunctionDefinition", "ModifierDefinition"):
            continue
        loops = [n for n in _walk(fn.get("body")) if n.get("nodeType") in LOOPS]
        for loop in loops:
            out.append(
                (
                    loop,
                    fn.get("name") or fn.get("kind") or "",
                    _loop_refusal(loop, fn, len(loops)),
                )
            )
    return out


def shape_refusals(cdef):
    """The functions of CDEF with a loop outside the erasure's shape, each with its first reason."""
    out = {}
    for _, fname, why in loop_shapes(cdef):
        if why is not None and fname not in out:
            out[fname] = why
    return out


def while_functions(ast, contract):
    """{function name: its while loop's AST node} for the functions of CONTRACT (solc's AST) whose
    one loop is a while loop the shape scan admits: the while route's (step 3w)."""
    cdefs = [
        n
        for n in (ast or {}).get("nodes", [])
        if n.get("nodeType") == "ContractDefinition" and n.get("name") == contract
    ]
    if len(cdefs) != 1:
        return {}
    shapes = loop_shapes(cdefs[0])
    count = {}
    for _, fname, _ in shapes:
        count[fname] = count.get(fname, 0) + 1
    return {
        fname: node
        for node, fname, why in shapes
        if why is None
        and count[fname] == 1
        and node.get("nodeType") == "WhileStatement"
    }


# --- step 3b: the discovered-invariant route -------------------------------------------------


def infer_driver(name, contract, fname, sel, nargs, call):
    """A module that runs one GenInfer step (CALL: `exportLeaves cfg "PATH"` or `emit cfg I μ`) on
    the same GenObl.Config gen_driver gives GenObl.run (the erasure route: no summary)."""
    text = gen_driver(name, contract, fname, sel, nargs)
    head, rest = text.split("def main : IO UInt32 :=\n", 1)
    first, cfg = rest.split("\n", 1)
    assert first.strip() == f"{GEN_MODULE}.run", first
    head = head.replace(
        f"import {GEN_MODULE}\n", f"import {GEN_MODULE}\nimport {INFER_MODULE}\n", 1
    )
    return (
        head
        + "open SolidCore.Refinement.Generic Verify.LoopSource.Equiv.Inv\n\n"
        + "def cfg : Verify.LoopSource.Equiv.GenObl.Config :=\n"
        + cfg.rstrip("\n")
        .replace("\n    ", "\n  ")
        .replace("    { stage0", "  { stage0", 1)
        + "\n\n"
        + f"def main : IO UInt32 :=\n  {INFER_MODULE}.{call}\n"
    )


def infer(run, lean_run, fd, name, contract, fname, sel, nargs, z3=None, why=""):
    """Step 3b in the function's directory FD: GenInfer exports the cut check's leaves with the tree
    of the source's own erasure, loop_infer.py proposes an invariant and a measure for them (Spacer,
    then interval bounds; untrusted), and GenInfer writes the obligation modules over allSeqsW.
    LEAN_RUN(file) runs a module's main. Returns {"out" (GenInfer's JSON line), "candidate",
    "report"}; raises Stop("infer", ...) with loop_infer.py's diagnosis otherwise."""
    fd = pathlib.Path(fd)
    leaves = fd / "leaves.json"
    (fd / "InferExport.lean").write_text(
        infer_driver(
            name,
            contract,
            fname,
            sel,
            nargs,
            f"exportLeaves cfg {json.dumps(str(leaves))}",
        )
    )
    rc, out, err = lean_run(fd / "InferExport.lean")
    if rc != 0 or not leaves.is_file():
        raise Stop("infer", f"the leaves export exits {rc}: {tail(err or out)}")
    cand = fd / "candidate.json"
    env = dict(os.environ, **({"Z3": z3} if z3 else {}))
    rc, out, err = run(
        [
            sys.executable,
            "-I",
            str(HERE / "loop_infer.py"),
            str(leaves),
            "--emit-candidate",
            str(cand),
        ],
        env=env,
    )
    report = {}
    for line in reversed((out or "").splitlines()):
        if line.startswith("{"):
            try:
                report = json.loads(line)
            except ValueError:
                pass
            break
    if rc != 0 or not cand.is_file():
        raise Stop(
            "infer",
            f"the generator refuses ({why}) and loop_infer.py finds no invariant "
            f"({report.get('discovery', 'exit ' + str(rc))}, engines {report.get('engines', {})}): {tail(err, 400)}",
        )
    c = json.loads(cand.read_text())
    (fd / "InferEmit.lean").write_text(
        infer_driver(
            name, contract, fname, sel, nargs, f"emit cfg {c['I_lean']} {c['mu_lean']}"
        )
    )
    rc, out, err = lean_run(fd / "InferEmit.lean")
    if rc != 0:
        raise Stop(
            "infer",
            f"GenInfer refuses loop_infer.py's {c.get('source')} candidate "
            f"(I = {c.get('I_math')}, mu = {c.get('mu_math')}): {tail(err or out)}",
        )
    return {"out": out, "candidate": c, "report": report}


# --- step 3w: the while route ------------------------------------------------------------------

ANNOTATION = re.compile(r"@custom:invariant\s+(.+?)\s*$")
ATOM = re.compile(
    r"^\s*([A-Za-z_][A-Za-z0-9_]*|\d+)\s*(<=|>=|==|<|>)\s*([A-Za-z_][A-Za-z0-9_]*|\d+)\s*$"
)


def loop_annotations(src_bytes, loop):
    """The @custom:invariant texts of the /// lines right above the loop node LOOP (solc's AST, its
    "src" byte offset into SRC_BYTES)."""
    try:
        start = int(str(loop.get("src", "")).split(":")[0])
    except ValueError:
        return []
    lines = src_bytes[:start].decode("utf-8", "replace").split("\n")[:-1]
    out = []
    for line in reversed(lines):
        s = line.strip()
        if not s.startswith("///"):
            break
        m = ANNOTATION.search(s[3:])
        if m:
            out.append(m.group(1))
    return list(reversed(out))


def annotated_candidate(texts, probe):
    """The source invariant of the annotations TEXTS over the source header's words (PROBE: the
    while probe's source system: base n, header names, steps and initial words), as loop_infer.py's
    formulas: each conjunct `a op b` of locals or literals, then, for every header word the step
    leaves alone, its equality with its word before the loop (the frame the annotation omits).
    None when a conjunct is outside this grammar or names no header word."""
    base, names = probe["n"], probe["names"]

    def term(t):
        if t.isdigit():
            return ["lit", int(t)]
        if t in names:
            return ["arg", base + names.index(t)]
        return None

    I = []
    for text in texts:
        for atom in text.split("&&"):
            m = ATOM.match(atom)
            if not m:
                return None
            a, op, b = term(m.group(1)), m.group(2), term(m.group(3))
            if a is None or b is None:
                return None
            I.append(
                {
                    "<=": ["le", a, b],
                    "<": ["lt", a, b],
                    ">=": ["le", b, a],
                    ">": ["lt", b, a],
                    "==": ["eq", a, b],
                }[op]
            )
    for j, (st, w0) in enumerate(zip(probe["steps"], probe["inits"])):
        if st == ["arg", base + j]:
            I.append(["eq", ["arg", base + j], w0])
    return I or None


def while_driver(name, contract, fname, sel, nargs, call):
    """A module that runs one WHILE_MODULE step (CALL: `probe cfg "SRC" "MIR"` or
    `emit cfg Is μs I μ`) on the GenObl.Config gen_driver gives GenObl.run."""
    text = gen_driver(name, contract, fname, sel, nargs)
    head, rest = text.split("def main : IO UInt32 :=\n", 1)
    first, cfg = rest.split("\n", 1)
    assert first.strip() == f"{GEN_MODULE}.run", first
    head = head.replace(
        f"import {GEN_MODULE}\n", f"import {GEN_MODULE}\nimport {WHILE_MODULE}\n", 1
    )
    return (
        head
        + "open SolidCore.Refinement.Generic Verify.LoopSource.Equiv.Inv\n\n"
        + "def cfg : Verify.LoopSource.Equiv.GenObl.Config :=\n"
        + cfg.rstrip("\n")
        .replace("\n    ", "\n  ")
        .replace("    { stage0", "  { stage0", 1)
        + "\n\n"
        + f"def main : IO UInt32 :=\n  {WHILE_MODULE}.{call}\n"
    )


def _infer(run, leaves, cand, z3, candidate=None):
    """loop_infer.py on LEAVES, writing CAND; with CANDIDATE (a JSON file), that invariant is
    screened (and a measure found) instead of discovered. Returns (rc, report, stderr)."""
    env = dict(os.environ, **({"Z3": z3} if z3 else {}))
    cmd = [
        sys.executable,
        "-I",
        str(HERE / "loop_infer.py"),
        str(leaves),
        "--emit-candidate",
        str(cand),
    ]
    if candidate is not None:
        cmd += ["--candidate", str(candidate)]
    rc, out, err = run(cmd, env=env)
    report = {}
    for line in reversed((out or "").splitlines()):
        if line.startswith("{"):
            try:
                report = json.loads(line)
            except ValueError:
                pass
            break
    return rc, report, err


def while_route(
    run, lean_run, fd, name, contract, fname, sel, nargs, z3=None, annotations=()
):
    """Step 3w in the function's directory FD. Returns {"out" (the emit step's JSON line),
    "source_invariant", "invariant", "probe"}; raises Stop("while", ...) with the step's reason."""
    fd = pathlib.Path(fd)
    src_leaves, mir_leaves = fd / "while-source.json", fd / "while-leaves.json"
    (fd / "WhileProbe.lean").write_text(
        while_driver(
            name,
            contract,
            fname,
            sel,
            nargs,
            f"probe cfg {json.dumps(str(src_leaves))} {json.dumps(str(mir_leaves))}",
        )
    )
    rc, out, err = lean_run(fd / "WhileProbe.lean")
    if rc != 0 or not src_leaves.is_file() or not mir_leaves.is_file():
        raise Stop("while", f"the while probe exits {rc}: {tail(err or out)}")
    probe = json.loads(src_leaves.read_text())
    src_cand = fd / "source-candidate.json"
    source = None
    ann = annotated_candidate(list(annotations), probe) if annotations else None
    if ann is not None:
        given = fd / "source-annotation.json"
        given.write_text(json.dumps({"I": ann}))
        rc, rep, _ = _infer(run, src_leaves, src_cand, z3, candidate=given)
        if rc == 0 and src_cand.is_file():
            source = "annotation"
    if source is None:
        src_cand.unlink(missing_ok=True)
        rc, rep, err = _infer(run, src_leaves, src_cand, z3)
        if rc != 0 or not src_cand.is_file():
            raise Stop(
                "while",
                "no source invariant: "
                + ("the annotation does not check and " if ann is not None else "")
                + f"loop_infer.py finds none ({rep.get('discovery', 'exit ' + str(rc))}, "
                f"engines {rep.get('engines', {})}): {tail(err, 300)}",
            )
        source = rep.get("source") or "discovered"
    sc = json.loads(src_cand.read_text())
    mir_cand = fd / "candidate.json"
    rc, rep, err = _infer(run, mir_leaves, mir_cand, z3)
    if rc != 0 or not mir_cand.is_file():
        raise Stop(
            "while",
            f"no MIR invariant for the while erasure's tree: loop_infer.py finds none "
            f"({rep.get('discovery', 'exit ' + str(rc))}, engines {rep.get('engines', {})}): {tail(err, 300)}",
        )
    mc = json.loads(mir_cand.read_text())
    (fd / "WhileEmit.lean").write_text(
        while_driver(
            name,
            contract,
            fname,
            sel,
            nargs,
            f"emit cfg {sc['I_lean']} {sc['mu_lean']} {mc['I_lean']} {mc['mu_lean']}",
        )
    )
    rc, out, err = lean_run(fd / "WhileEmit.lean")
    if rc != 0:
        raise Stop(
            "while",
            f"GenWhile refuses the candidates (source I = {sc.get('I_math')}, mu = {sc.get('mu_math')}; "
            f"MIR I = {mc.get('I_math')}, mu = {mc.get('mu_math')}): {tail(err or out)}",
        )
    return {
        "out": out,
        "source_invariant": {
            "source": source,
            "I": sc.get("I_math"),
            "mu": sc.get("mu_math"),
        },
        "invariant": {
            "source": mc.get("source"),
            "I": mc.get("I_math"),
            "mu": mc.get("mu_math"),
        },
        "probe": {"exit": probe.get("exit"), "names": probe.get("names")},
    }


# --- step 3a: the abstract-exit route -----------------------------------------------------------


def abs_cfg_text(name, contract, fname, sel, nargs):
    """gen_driver's Config literal for FNAME, indented as a definition's body."""
    text = gen_driver(name, contract, fname, sel, nargs)
    _head, rest = text.split("def main : IO UInt32 :=\n", 1)
    first, cfg = rest.split("\n", 1)
    assert first.strip() == f"{GEN_MODULE}.run", first
    return (
        cfg.rstrip("\n")
        .replace("\n    ", "\n  ")
        .replace("    { stage0", "  { stage0", 1)
    )


def abs_driver(name, contract, fname, sel, nargs, call):
    """A module that runs one ABS_MODULE step (CALL: probe cfg, or emit cfg Is mu cfgText where
    cfgText is the configuration's own text for the emitted module) on gen_driver's Config."""
    head = gen_driver(name, contract, fname, sel, nargs).split(
        "def main : IO UInt32 :=\n", 1
    )[0]
    head = head.replace(
        f"import {GEN_MODULE}\n", f"import {GEN_MODULE}\nimport {ABS_MODULE}\n", 1
    )
    return (
        head
        + "def cfg : Verify.LoopSource.Equiv.GenObl.Config :=\n"
        + abs_cfg_text(name, contract, fname, sel, nargs)
        + "\n\n"
        + f"def main : IO UInt32 :=\n  {ABS_MODULE}.{call}\n"
    )


def lean_string(s):
    """S as a Lean string literal."""
    out = ['"']
    for ch in s:
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ord(ch) < 0x20 or ord(ch) == 0x7F:
            out.append(f"\\x{ord(ch):02x}")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


WEXPR = "SolidCore.Refinement.Generic.WExpr"
INVF = "Verify.LoopSource.Equiv.Inv.F"


def lean_term(t):
    """A term (["arg", k], ["lit", n] or ["sub", a, b]) as a Lean WExpr."""
    if t[0] == "arg" and isinstance(t[1], int) and t[1] >= 0:
        return f"({WEXPR}.arg {t[1]})"
    if t[0] == "lit" and isinstance(t[1], int) and 0 <= t[1] < 2**256:
        return f"({WEXPR}.lit {t[1]})"
    if t[0] == "sub" and len(t) == 3:
        return f"({WEXPR}.bin SolidCore.Refinement.Generic.BinOp.sub {lean_term(t[1])} {lean_term(t[2])})"
    raise Stop("while", f"a term outside the abstract-exit route's grammar: {t!r}")


def lean_formula(f):
    """An abstract_candidate formula (["le" | "lt" | "eq", a, b], ["lin", a, b, c, d] for
    a + d = b + c, or ["or", f, g]) as a Lean Inv.F."""
    if f[0] in ("le", "lt", "eq") and len(f) == 3:
        return f"({INVF}.{f[0]} {lean_term(f[1])} {lean_term(f[2])})"
    if f[0] == "lin" and len(f) == 5:
        return f"({INVF}.lin {' '.join(lean_term(t) for t in f[1:])})"
    if f[0] == "or" and len(f) == 3:
        return f"({INVF}.or {lean_formula(f[1])} {lean_formula(f[2])})"
    raise Stop("while", f"a formula outside the abstract-exit route's grammar: {f!r}")


def _split_top(text, sep):
    """TEXT split at each SEP outside parentheses; None when the parentheses do not balance."""
    out, depth, cur, i = [], 0, "", 0
    while i < len(text):
        c = text[i]
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth < 0:
                return None
        if depth == 0 and text.startswith(sep, i):
            out.append(cur)
            cur, i = "", i + len(sep)
            continue
        cur += c
        i += 1
    if depth != 0:
        return None
    out.append(cur)
    return out


def _unwrap(text):
    """TEXT without the parentheses that enclose all of it."""
    t = text.strip()
    while t.startswith("(") and t.endswith(")"):
        inner = _split_top(t[1:-1], "\x00")
        if inner is None:
            break
        t = t[1:-1].strip()
    return t


OPERAND = r"([A-Za-z_][A-Za-z0-9_]*|\d+)"
LIN_L = re.compile(rf"^\s*{OPERAND}\s*\+\s*(\d+)\s*==\s*{OPERAND}\s*$")
LIN_R = re.compile(rf"^\s*{OPERAND}\s*==\s*{OPERAND}\s*\+\s*(\d+)\s*$")


def abstract_candidate(texts, probe):
    """The source invariant of the annotations TEXTS over the source header's words for the
    abstract-exit route (PROBE: GenA.probe's base, names, steps and initial words): each conjunct
    (split at && outside parentheses) a disjunction (||) of atoms a op b (op one of <=, <, >=, >, ==)
    or a + k == b, of header locals or literals; then, for every header word the step leaves alone
    and whose initial word is a call word or a literal, its equality with that word (the frame the
    annotation omits). None when a conjunct is outside this grammar or names no header word."""
    base, names = probe["n"], probe["names"]

    def term(t):
        if t.isdigit():
            return ["lit", int(t)]
        if t in names:
            return ["arg", base + names.index(t)]
        return None

    def atom(text):
        m = ATOM.match(text)
        if m:
            a, op, b = term(m.group(1)), m.group(2), term(m.group(3))
            if a is None or b is None:
                return None
            return {
                "<=": ["le", a, b],
                "<": ["lt", a, b],
                ">=": ["le", b, a],
                ">": ["lt", b, a],
                "==": ["eq", a, b],
            }[op]
        m = LIN_L.match(text)
        if m:
            a, k, b = term(m.group(1)), int(m.group(2)), term(m.group(3))
        else:
            m = LIN_R.match(text)
            if not m:
                return None
            b, a, k = term(m.group(1)), term(m.group(2)), int(m.group(3))
        if a is None or b is None or k >= 2**256:
            return None
        return ["lin", a, b, ["lit", 0], ["lit", k]]

    I = []
    for text in texts:
        conj = _split_top(text, "&&")
        if conj is None:
            return None
        for c in conj:
            disj = _split_top(_unwrap(c), "||")
            if disj is None:
                return None
            fs = [atom(_unwrap(d)) for d in disj]
            if any(f is None for f in fs):
                return None
            f = fs[-1]
            for g in reversed(fs[:-1]):
                f = ["or", g, f]
            I.append(f)
    for j, (st, w0) in enumerate(zip(probe.get("steps", []), probe.get("inits", []))):
        simple = isinstance(w0, list) and len(w0) == 2 and w0[0] in ("arg", "lit")
        if st == ["arg", base + j] and simple and w0 != ["arg", base + j]:
            I.append(["eq", ["arg", base + j], w0])
    return I or None


def _operand(node, names, base):
    """A condition operand (an identifier of a header local, or a number literal) as a term."""
    t = node.get("nodeType")
    if t == "Identifier" and node.get("name") in names:
        return ["arg", base + names.index(node["name"])]
    if t == "Literal" and node.get("kind") == "number":
        v = str(node.get("value", ""))
        if v.isdigit() and not node.get("subdenomination"):
            return ["lit", int(v)]
    return None


def abstract_measure(loop, names, base):
    """The measure of the while loop LOOP (solc's AST) over the source header's words: b - a for
    the condition a < b (a - b for a > b), each side a header local or a literal; None for any other
    condition (the route then refuses: no measure)."""
    c = (loop or {}).get("condition") or {}
    if c.get("nodeType") != "BinaryOperation" or c.get("operator") not in ("<", ">"):
        return None
    a = _operand(c.get("leftExpression") or {}, names, base)
    b = _operand(c.get("rightExpression") or {}, names, base)
    if a is None or b is None:
        return None
    return ["sub", b, a] if c["operator"] == "<" else ["sub", a, b]


def abstract_route(lean_run, fd, name, contract, fname, sel, nargs, annotations, loop):
    """Step 3a in the function's directory FD: GenA.probe, the source invariant of the loop's
    @custom:invariant (ANNOTATIONS) and the measure of its condition (LOOP), then GenA.emit, which
    refuses a coupled or source sequent a traced call refutes. Returns {"out" (the emit step's
    generator line), "route", "source_invariant", "probe"}; raises Stop("while", ...) with why."""
    fd = pathlib.Path(fd)
    (fd / "AbsProbe.lean").write_text(
        abs_driver(name, contract, fname, sel, nargs, "probe cfg")
    )
    rc, out, err = lean_run(fd / "AbsProbe.lean")
    lines = [l for l in (out or "").splitlines() if l.startswith("{")]
    if rc != 0 or not lines:
        raise Stop("while", f"the abstract probe exits {rc}: {tail(err or out)}")
    try:
        probe = json.loads(lines[-1])
    except ValueError as e:
        raise Stop("while", f"the abstract probe's line is not JSON: {e}") from None
    base, names = probe.get("base"), probe.get("names")
    if (
        probe.get("format") != "abstract probe 1"
        or not isinstance(base, int)
        or not isinstance(names, list)
        or not all(isinstance(n, str) for n in names)
    ):
        raise Stop(
            "while", f"the abstract probe's line is malformed: {lines[-1][:200]}"
        )
    if not annotations:
        raise Stop(
            "while",
            "the loop has no @custom:invariant: the abstract-exit route takes the source "
            "invariant from the annotation",
        )
    I = abstract_candidate(
        list(annotations),
        {
            "n": base,
            "names": names,
            "steps": probe.get("steps") or [],
            "inits": probe.get("inits") or [],
        },
    )
    if I is None:
        raise Stop(
            "while",
            "the loop's @custom:invariant is outside the route's grammar (conjuncts of "
            "disjunctions of a op b or a + k == b, of header locals or literals, op one of "
            "<=, <, >=, >, ==)",
        )
    mu = abstract_measure(loop, names, base)
    if mu is None:
        raise Stop(
            "while",
            "no measure: the abstract-exit route reads it from a condition a < b or a > b "
            "of header locals or literals",
        )
    Is = "[" + ", ".join(lean_formula(f) for f in I) + "]"
    cfg_text = abs_cfg_text(name, contract, fname, sel, nargs)
    (fd / "AbsEmit.lean").write_text(
        abs_driver(
            name,
            contract,
            fname,
            sel,
            nargs,
            f"emit cfg {Is} {lean_term(mu)} {lean_string(cfg_text)}",
        )
    )
    rc, out, err = lean_run(fd / "AbsEmit.lean")
    if rc != 0:
        raise Stop(
            "while",
            f"GenA refuses the invariant {I!r} and measure {mu!r}: {tail(err or out)}",
        )
    return {
        "out": out,
        "route": "while-abstract",
        "source_invariant": {"source": "annotation", "I": I, "mu": mu},
        "probe": {
            "base": base,
            "names": names,
            "nested": probe.get("nested"),
            "theta": probe.get("theta"),
            "pairs": probe.get("pairs"),
        },
    }
