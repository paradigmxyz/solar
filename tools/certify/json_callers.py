"""The JSON entry points of fixed_fuel.py and loop_resources.py, driven through their real callers
(generic.py's lifecycle_loop_resources and loop_resources, loop_final.py's resources and
plain_modules) on checked-in sources, with only the Lean build replaced. outputs(certify_dir)
returns what each caller produced, as JSON; test_json_callers.py compares it with the outputs the
same callers produced before the modules were typed (testdata/json_callers/expected.json)."""

import argparse
import contextlib
import json
import pathlib
import sys
import tempfile


def outputs(certify, solar, solc):
    certify = pathlib.Path(certify)
    sys.path.insert(0, str(certify))
    import generic
    import loop_final

    td = certify / "testdata"
    out = {}

    # generic.lifecycle_loop_resources -> loop_resources.for_run, with the joint consumer.
    counter = td / "loop_any_caller" / "Counter.sol"
    import keccak

    ast, _ = generic.solc_ast(solc, counter)
    sigs = [
        "bump(uint256)",
        "count()",
        "increment()",
        "limit()",
        "max(uint256,uint256)",
    ]
    ids = {s: int.from_bytes(keccak.keccak256(s.encode())[:4], "big") for s in sigs}
    fns = [{"sig": s, "sel": ids[s]} for s in sigs]
    bind = json.loads((td / "lifecycle_bind" / "counter-bind.json").read_text())
    built = {}

    def lifecycle_build(lean_dir, name, source_text, mod, text, cache):
        built[mod] = text
        return True, ""

    old = generic.lifecycle_build
    generic.lifecycle_build = lifecycle_build
    try:
        with tempfile.TemporaryDirectory() as d:
            rec = generic.lifecycle_loop_resources(
                argparse.Namespace(probe_cache=None),
                solar,
                counter,
                "counter_lc",
                "Counter",
                ast,
                fns,
                bind,
                pathlib.Path(d),
                "",
                pathlib.Path(d),
            )
    finally:
        generic.lifecycle_build = old
    out["lifecycle_loop_resources"] = {
        "record": rec,
        "LoopResources.lean": built.get("LoopResources"),
    }

    # generic.loop_resources -> fixed_fuel.contract_of, obligation, verdict_line.
    old = generic.build_solar
    generic.build_solar = lambda: solar
    try:
        for name in ("bounded", "word_limit", "nested"):
            src = certify / "examples" / "fixed_fuel" / f"{name}.sol"
            a2, _ = generic.solc_ast(solc, src)
            record = {}
            try:
                generic.loop_resources(record, src, a2, None)
                failed = None
            except generic.Failed as e:
                failed = str(e)
            out[f"loop_resources:{name}"] = {"record": record, "failed": failed}
    finally:
        generic.build_solar = old

    # loop_final.resources -> loop_resources.obligation, generate; plain_modules -> noloop.
    with tempfile.TemporaryDirectory() as tmp:
        plain, _err = generic.export_stages(solar, counter, "Counter", tmp)
        gen = pathlib.Path(tmp) / "gen" / "Counter"
        for restrict in (False, True):
            text, facts = loop_final.resources(
                "counter_lc",
                "Counter",
                gen,
                plain,
                0xB20EB4C4,
                1,
                ["uint256"],
                restrict=restrict,
            )
            out[f"loop_final.resources:restrict={restrict}"] = {
                "text": text,
                "facts": facts,
            }
        st = {
            "ns": "SolarTV.Milestone.X",
            "compose": "c_mir_to_evmir",
            "first": "stage0",
            "last": facts["final_evm_ir"],
        }
        files, shape, info = loop_final.plain_modules(
            "counter_lc",
            "Counter",
            gen,
            plain,
            st,
            facts,
            "counter_lc.LoopResources",
            {"fname": "count", "sig": "count()", "sel": ids["count()"], "params": []},
        )
        out["loop_final.plain_modules:count"] = {
            "files": {
                str(k): v
                for k, v in (files.items() if isinstance(files, dict) else files)
            },
            "shape": shape,
            "info": info,
        }
    # The temporary directories' names are not outputs.
    return json.loads(json.dumps(out, default=str).replace(tmp, "TMP"))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("certify")
    ap.add_argument("--solar", required=True)
    ap.add_argument("--solc", required=True)
    a = ap.parse_args()
    with contextlib.redirect_stdout(sys.stderr):
        o = outputs(a.certify, a.solar, a.solc)
    print(json.dumps(o, indent=1, ensure_ascii=False, sort_keys=True))
