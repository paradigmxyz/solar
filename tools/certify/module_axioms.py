"""The module-wide axiom guard the driver runs after each build of generated modules.

check_final.lean refuses a final whose own axioms go beyond propext, Classical.choice and
Quot.sound, and, over the final's closure, any declaration of the run's generated modules that does.
Modules the final does not import (a loop's obligations, the spec inventory, a probe's Source) are
checked here, right after lake builds them: ``check_final.lean --axioms ROOT MODULE...`` imports the
built MODULE arguments and refuses unless every declaration of every module under ROOT they reach, used or
not, depends only on those three axioms, so an unused lemma proved by ``sorry`` (``sorryAx``) or an
``axiom`` a generated module declares is refused, not left beside a clean final.
"""

import pathlib

CHECK = pathlib.Path(__file__).resolve().parent / "check_final.lean"


def guard(run, lake, lean_dir, env, root, modules):
    """None when the guard passes on MODULES (dotted names under ROOT, already built in LEAN_DIR),
    else why not. RUN(cmd, cwd=, env=) returns (rc, out, err); LAKE is the caller's lake prefix."""
    mods = sorted({m.replace("/", ".") for m in modules})
    if not mods:
        return None
    rc, out, err = run(
        [*lake, "env", "lean", "--run", str(CHECK), "--axioms", root, *mods],
        cwd=lean_dir,
        env=env,
    )
    if rc == 0 and "MODULE-AXIOMS " in out:
        return None
    lines = [
        l.removeprefix("check_final: ")
        for l in (err + out).splitlines()
        if "module axioms" in l or "--axioms" in l
    ]
    return "module axioms: " + (" | ".join(lines) or (err + out).strip()[-300:])[:500]
