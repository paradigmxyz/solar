#!/usr/bin/env python3
"""Generate, check and replay WhileSum's bounded loop certificate on macOS."""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

import generic
import loop_cuts
import loop_final
import spec_connect
from native_counter import (
    HERE,
    command,
    copy_build_cache,
    pinned_checkout,
    sha_file,
)


class NativeAudit:
    """Run the pinned auditor and the native replay entry point inside Seatbelt."""

    def __init__(self, lean_dir, env, memory, log):
        self.lean_dir = lean_dir
        self.env = env.copy()
        self.log = log
        self.memory = memory
        self.lean = self.lake_env("which", "lean")
        self.env["LEAN_SYSROOT"] = str(Path(self.lean).resolve().parent.parent)
        self.env["LEAN_PATH"] = self.lake_env("printenv", "LEAN_PATH")

    def lake_env(self, *args):
        return (
            command(["lake", "env", *args], self.lean_dir, self.env, capture=True)
            .decode()
            .strip()
        )

    def worker(self, script, *args):
        policy = "(version 1) (allow default) (deny network*) (deny process-fork) (deny file-write*)"
        return self.logged(
            [
                "/usr/bin/sandbox-exec",
                "-p",
                policy,
                self.lean,
                f"-M{self.memory}",
                "-R",
                script.parent,
                "--run",
                script,
                *args,
            ],
            cwd=self.lean_dir,
            env=self.env,
        )

    def logged(self, cmd, **kw):
        rc, out, err = generic.run(cmd, timeout=1800, **kw)
        with self.log.open("a") as stream:
            print(f"{list(map(str, cmd))!r}\n{out}{err}", file=stream)
        return rc, out, err

    def run(self, cmd, **kw):
        # The pinned CLI has an interpreted entry point; use it for the same checks
        # without compiling a second native executable from the Lean libraries.
        i = len(loop_cuts.LAKE)
        if cmd[:i] == loop_cuts.LAKE and cmd[i : i + 2] == ["exe", "certify"]:
            return self.worker(self.lean_dir / "Certify/Main.lean", *cmd[i + 2 :])
        return self.logged(cmd, **kw)

    def replay(self, name, runtime, root, *, bank_mapping=False):
        script = HERE / "native_replay.lean"
        out = self.log.parent
        if root is None:
            shape = json.loads(
                (self.lean_dir / "Certified" / name / "shape.json").read_text()
            )
            args = ["bank-mapping"] if bank_mapping else [name, shape["proof_module"]]
            changed = f"{int(runtime[:2], 16) ^ 1:02x}" + runtime[2:]
            rc, stdout, stderr = self.worker(script, *args, changed)
            control = loop_cuts.certify_result(stdout).get("error", "")
            if rc != 1 or not control.startswith("fresh-byte gate:"):
                raise loop_final.Refused(
                    "replay", f"wrong-byte control: {control or stderr}"
                )
            args.append(runtime)
            tag = "final"
        else:
            mod, theorem, statement, tag = root
            args = ["witness", mod, theorem, statement]
            control = None

        rc, stdout, stderr = self.worker(script, *args)
        report = loop_cuts.certify_result(stdout)
        if rc != 0 or not report.get("constants") or not report.get("theorem_proofs"):
            raise loop_final.Refused(
                "replay", report.get("error") or (stderr + stdout).strip()[-500:]
            )
        audit = report.get("audit", {})
        premises = audit.get("conditional_premises", [])
        if bank_mapping and premises != ["SolidCore.Spec.MapSlotsSeparated [0]"]:
            raise loop_final.Refused("replay", "Bank's mapping premise is missing")
        report.update(
            mode="macos-native-kernel-replay",
            worker_isolation="Seatbelt read-only replay",
            lean_sha256=sha_file(Path(self.lean)),
            runtime_negative_control=control,
        )
        receipt = out / f"{tag}-replay.json"
        receipt.write_text(json.dumps(report, indent=2) + "\n")
        return {
            "closure": report["constants"],
            "theorem_proofs": report["theorem_proofs"],
            "replayed_count": report["constants"],
            "trusted_count": 0,
            "receipt": str(receipt),
            "receipt_sha256": sha_file(receipt),
            "axioms": audit.get("axioms"),
            **({"conditional_premises": premises} if premises else {}),
        }


def prove(args):
    if sys.platform != "darwin":
        raise ValueError("native WhileSum replay requires macOS Seatbelt")
    base = args.lean_dir.resolve(strict=True)
    cache = args.cache.resolve(strict=True) if args.cache else base
    out = args.out.resolve()
    out.mkdir(parents=True)
    solar = args.solar.resolve(strict=True)
    verify = args.solar_verify.resolve(strict=True)
    solc = args.solc.resolve(strict=True)
    os.environ.update(
        LEAN_NUM_THREADS="1",
        CERTIFY_LAKE_JOBS="1",
        SOLC=str(solc),
        SOLAR_VERIFY_Z3=str(args.z3.resolve(strict=True)),
    )
    pin = (HERE / "solidity-lean.rev").read_text().strip()
    pinned_checkout(base, pin, os.environ)
    solc_pin = spec_connect.pinned_solc(base, str(solc), revision=pin)
    if isinstance(solc_pin, str):
        raise ValueError(solc_pin)
    lean_dir = out / "solidity-lean"
    generic.git(base, "clone", "--quiet", "--shared", str(base), str(lean_dir))
    generic.git(lean_dir, "checkout", "--quiet", "--detach", pin)
    build_cache = copy_build_cache(cache, lean_dir, out, os.environ)
    command(
        [
            "lake",
            "-R",
            f"-KleanMemory={args.memory_mb}",
            "build",
            "+Certify.Audit:olean",
        ],
        lean_dir,
        os.environ,
    )

    src = HERE / "examples/while_sum.sol"
    source_sha = sha_file(src)
    name = generic.run_name(src)
    contract = "WhileSum"
    d = lean_dir / "Certified" / name
    d.mkdir(parents=True)
    ast, _ = generic.solc_ast(str(solc), src)
    runtime, err = generic.solar_runtime(solar, src, contract)
    if runtime is None:
        raise ValueError(f"Solar cannot emit WhileSum: {err.strip()}")
    rc, body, err = generic.frontend(
        lean_dir, src, source_sha, name, contract, str(solc)
    )
    if rc != 0:
        raise ValueError(f"the source importer refused WhileSum: {err.strip()}")
    (d / "Source.lean").write_text(generic.source_lean(body))
    generic.declare_lean_lib(
        lean_dir / "lakefile.lean",
        name,
        f'\nlean_lib «{name}» where\n  srcDir := "Certified"\n  globs := #[.submodules `{name}]\n',
    )
    env = dict(os.environ)
    command([*loop_cuts.LAKE, "build", "+Certify.Cli:olean"], lean_dir, env)
    audit = NativeAudit(lean_dir, env, args.memory_mb, out / "commands.log")
    heads, cuts, blocked = loop_cuts.hook(
        run=audit.run,
        solar=lambda: solar,
        verify=lambda: verify,
        z3=env["SOLAR_VERIFY_Z3"],
        src=src,
        ast=ast,
        contract=contract,
        name=name,
        work=out,
        stages=lambda tool, tmp: generic.export_stages(tool, src, contract, tmp),
        lean_dir=lambda: lean_dir,
        lake_env=lambda _: env,
        log=generic.log,
    )
    record = {
        "name": name,
        "source": {"file": str(src), "sha256": source_sha},
        "solidity_lean": pin,
        "solc": {"path": solc_pin[0], "version": solc_pin[1], "sha256": solc_pin[2]},
        "solar_sha256": sha_file(solar),
        **build_cache,
        "loop_heads": heads,
        "loop_cuts": cuts,
        "loop_cuts_blocked": blocked,
    }
    if blocked or not cuts:
        (out / "record.json").write_text(json.dumps(record, indent=2) + "\n")
        raise ValueError(f"WhileSum loop obligations were refused: {blocked}")
    verify_pin = {"binary": str(verify), "sha256": sha_file(verify)}
    errors = loop_final.attach(
        record,
        run=audit.run,
        name=name,
        contract=contract,
        ast=ast,
        solar=solar,
        src=src,
        work=out,
        lean_dir=lean_dir,
        lake_env=env,
        plain=runtime,
        log=generic.log,
        spec_tool=(verify, verify_pin),
        replay=lambda _run, _dir, n, _env, root=None: audit.replay(n, runtime, root),
    )
    receipt = out / "record.json"
    receipt.write_text(json.dumps(record, indent=2) + "\n")
    if errors:
        raise ValueError(f"WhileSum certificate was refused: {record['loop_final']}")
    final = record["loop_final"]
    if not isinstance(final["spec"], dict) or final["nonvacuous"] is not True:
        raise ValueError(
            "the replay did not establish WhileSum's NatSpec and non-vacuity witness"
        )
    if set(final["replay_succeeds"]) != {"sum"}:
        raise ValueError("the replay did not cover WhileSum's success witness")
    generic.log(
        f"NATIVE-REPLAYED WhileSum: {final['replay']['closure']} constants. {receipt}"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("lean-dir", "solar", "solar-verify", "solc", "z3", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--memory-mb", type=int, default=12000)
    args = parser.parse_args()
    if args.memory_mb <= 0:
        parser.error("--memory-mb must be positive")
    try:
        prove(args)
    except (OSError, ValueError, subprocess.SubprocessError, generic.Failed) as error:
        parser.exit(1, f"native WhileSum replay: {error}\n")


if __name__ == "__main__":
    main()
