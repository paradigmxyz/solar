#!/usr/bin/env python3
"""The module-wide axiom guard (check_final.lean --axioms and its pass over the final's generated
modules; module_axioms.guard): a generated module's unused declaration that depends on sorryAx, or
an axiom a generated module declares, is refused, though the final never uses it.

Needs the pinned Lean (CERTIFY_TEST_LEAN, else elan's v4.35.0 toolchain, else lean on PATH)."""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import module_axioms

CHECK = HERE / "check_final.lean"


def find_lean():
    cands = [
        os.environ.get("CERTIFY_TEST_LEAN"),
        str(pathlib.Path.home() / ".elan/toolchains/leanprover--lean4---v4.35.0/bin/lean"),
        shutil.which("lean"),
    ]
    for c in cands:
        if c and pathlib.Path(c).is_file():
            r = subprocess.run([c, "--version"], capture_output=True, text=True, check=False)
            if r.returncode == 0 and "4.35.0" in r.stdout:
                return c
    return None


LEAN = find_lean()

STATEMENT = """namespace Certified.n.Final
/-- A statement only classical logic proves. -/
def Statement : Prop := ∀ p : Prop, p ∨ ¬p
end Certified.n.Final
"""
AUX_CLEAN = """theorem n_aux_ok (a : Nat) : a + 0 = a := Nat.add_zero a
"""
# The unused declaration the guard must refuse: nothing the final uses depends on it.
AUX_SORRY = """theorem n_aux_ok (a : Nat) : a + 0 = a := Nat.add_zero a
theorem n_aux_unused (a : Nat) : a + 0 = a + 1 := by sorry
"""
AUX_AXIOM = """axiom n_aux_trust : (1 : Nat) = 2
theorem n_aux_ok (a : Nat) : a + 0 = a := Nat.add_zero a
"""
FINAL = """import n.Statement
import n.Helper
namespace Certified.n.Final
theorem final : Statement := fun p => Classical.em p
end Certified.n.Final
"""


@unittest.skipUnless(LEAN, "needs Lean 4.35.0")
class ModuleAxioms(unittest.TestCase):
    def build(self, aux):
        """A package with modules n.Statement, n.Helper (AUX) and n.Final, compiled to oleans."""
        d = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        out = d / "out"
        (d / "n").mkdir()
        (out / "n").mkdir(parents=True)
        # check_final finds the sysroot with lean --print-prefix: the pinned lean first on PATH.
        path = f"{pathlib.Path(LEAN).parent}:{os.environ.get('PATH', '')}"
        env = dict(os.environ, LEAN_PATH=str(out), PATH=path)
        for m, text in (("Statement", STATEMENT), ("Helper", aux), ("Final", FINAL)):
            (d / "n" / f"{m}.lean").write_text(text)
            r = subprocess.run(
                [LEAN, "-o", str(out / "n" / f"{m}.olean"), str(d / "n" / f"{m}.lean")],
                cwd=d, env=env, capture_output=True, text=True, check=False,
            )
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return d, env

    def check(self, d, env, *args):
        r = subprocess.run(
            [LEAN, "--run", str(CHECK), *args], cwd=d, env=env, capture_output=True, text=True, check=False
        )
        return r.returncode, r.stdout, r.stderr

    def test_clean_modules_pass(self):
        d, env = self.build(AUX_CLEAN)
        rc, out, err = self.check(d, env, "--axioms", "n", "n.Final")
        self.assertEqual(rc, 0, err)
        self.assertIn("MODULE-AXIOMS ", out)
        self.assertIn("in 3 modules of n", out)
        rc, out, err = self.check(d, env, "n", "n.Final")
        self.assertEqual(rc, 0, err)
        self.assertIn("MODULE-AXIOMS ", out)

    def test_unused_sorry_refused(self):
        """The final is clean (its own axioms are propext, Classical.choice and Quot.sound), and the
        sorry lemma beside it is used by nothing: both modes refuse it by name."""
        d, env = self.build(AUX_SORRY)
        rc, out, err = self.check(d, env, "--axioms", "n", "n.Helper")
        self.assertEqual(rc, 1)
        self.assertIn("n_aux_unused (module n.Helper) depends on [sorryAx]", err)
        self.assertNotIn("n_aux_ok ", err)
        rc, out, err = self.check(d, env, "n", "n.Final")
        self.assertEqual(rc, 1)
        self.assertIn("n_aux_unused (module n.Helper) depends on [sorryAx]", err)
        self.assertNotIn("check_final: Certified.n.Final.final : ", out)

    def test_declared_axiom_refused(self):
        d, env = self.build(AUX_AXIOM)
        rc, out, err = self.check(d, env, "--axioms", "n", "n.Final")
        self.assertEqual(rc, 1)
        self.assertIn("n_aux_trust (module n.Helper) depends on [n_aux_trust]", err)

    def test_scope_and_missing_module(self):
        d, env = self.build(AUX_CLEAN)
        rc, _, err = self.check(d, env, "--axioms", "m", "n.Final")
        self.assertEqual(rc, 1)
        self.assertIn("is not a module under m", err)
        rc, _, _ = self.check(d, env, "--axioms", "n", "n.Missing")
        self.assertNotEqual(rc, 0)

    def test_driver_guard(self):
        """module_axioms.guard, as the driver calls it after a build."""
        def run(cmd, cwd=None, env=None):
            cmd = [LEAN if c == "lean" else c for c in cmd]
            r = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, check=False)
            return r.returncode, r.stdout, r.stderr

        d, env = self.build(AUX_CLEAN)
        self.assertIsNone(module_axioms.guard(run, [], d, env, "n", ["n/Final"]))
        self.assertIsNone(module_axioms.guard(run, [], d, env, "n", []))
        d, env = self.build(AUX_SORRY)
        why = module_axioms.guard(run, [], d, env, "n", ["n.Final"])
        self.assertIsNotNone(why)
        self.assertIn("n_aux_unused (module n.Helper) depends on [sorryAx]", why)


if __name__ == "__main__":
    unittest.main()
