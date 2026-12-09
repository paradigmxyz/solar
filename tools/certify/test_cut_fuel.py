#!/usr/bin/env python3
"""certify.py's fixed fuel on the cut-point route (loop_bound) and shape_gen.py's reading of it
(last_stage, ends_term): the bound is found only for loops whose iterations the code fixes, and
shape_gen takes cut-point stages only with the final EVM IR's fixed fuel."""

import contextlib
import io
import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import certify
import cutpoints
import shape_gen


def module(*funcs):
    """A first lowered MIR module in the exporter's text form, one function per FUNCS entry
    (name, [(phis, insts, term)])."""
    out = [
        "def stage0 : MIR.Lowered.Module :=",
        "  { entry := 0,",
        "    functions := [",
    ]
    fs = []
    for name, blocks in funcs:
        bs = []
        for i, (phis, insts, term) in enumerate(blocks):
            bs.append(
                f"      -- bb{i}\n      ⟨{phis},\n        [{', '.join(insts)}],\n        {term}⟩"
            )
        fs.append(
            f"    -- @{name}\n    {{ params := [],\n      blocks := [\n"
            + ",\n".join(bs)
            + "] }"
        )
    return "\n".join(out) + "\n" + ",\n".join(fs) + "] }\n"


def counted(n, init=".const 0"):
    """for (i = INIT; i != N; i++) { mload }"""
    return [
        ("[]", [".heapFloor 85 128"], ".jump 1"),
        (
            f"[(46, [(0, {init}), (2, .value 48)])]",
            [f".pure 47 .eq [.value 46, .const {n}]"],
            ".branch (.value 47) 3 2",
        ),
        (
            "[]",
            [
                ".effect (some 52) .mload [.value 85]",
                ".pure 48 .add [.value 46, .const 1]",
            ],
            ".jump 1",
        ),
        ("[]", [], ".ret (.const 0) (.const 32)"),
    ]


class LoopBound(unittest.TestCase):
    def test_copy_loop_of_one_word(self):
        # The encoding of a uint256[1]: a phi of 0 from the entry and 1 from the body.
        blocks = [
            ("[]", [".heapFloor 85 128"], ".jump 1"),
            (
                "[(46, [(0, .const 0), (2, .const 1)])]",
                [".pure 47 .eq [.value 46, .const 0]"],
                ".branch (.value 47) 2 3",
            ),
            ("[]", [".effect (some 52) .mload [.value 85]"], ".jump 1"),
            ("[]", [], ".ret (.const 0) (.const 32)"),
        ]
        self.assertEqual(certify.loop_bound(module(("f", blocks))), 2)

    def test_counted_loops_sum(self):
        self.assertEqual(
            certify.loop_bound(module(("f", counted(3)), ("g", counted(5)))), 4 + 6
        )

    def test_no_loop(self):
        blocks = [
            (
                "[]",
                [".effect (some 1) .calldataload [.const 4]"],
                ".branch (.value 1) 1 2",
            ),
            ("[]", [], ".stop"),
            ("[]", [], ".ret (.const 0) (.const 32)"),
        ]
        self.assertEqual(certify.loop_bound(module(("f", blocks))), 0)

    def test_undecided_branch_outside_the_loop_forks(self):
        # f: on a nonzero calldata word a counted loop of 2 (3 header visits), else stop.
        blocks = [
            (
                "[]",
                [".effect (some 1) .calldataload [.const 4]"],
                ".branch (.value 1) 1 5",
            ),
            ("[]", [".heapFloor 85 128"], ".jump 2"),
            (
                "[(46, [(1, .const 0), (3, .value 48)])]",
                [".pure 47 .eq [.value 46, .const 2]"],
                ".branch (.value 47) 4 3",
            ),
            ("[]", [".pure 48 .add [.value 46, .const 1]"], ".jump 2"),
            ("[]", [], ".ret (.const 0) (.const 32)"),
            ("[]", [], ".stop"),
        ]
        self.assertEqual(certify.loop_bound(module(("f", blocks))), 3)

    def test_limit_from_calldata_is_refused(self):
        blocks = counted(3, init=".value 9")
        blocks[0] = ("[]", [".effect (some 9) .calldataload [.const 4]"], ".jump 1")
        with self.assertRaises(cutpoints.Unsupported) as e:
            certify.loop_bound(module(("f", blocks)))
        self.assertIn("inside a loop", str(e.exception))

    def test_checked_add_in_the_body_forks_to_its_panic(self):
        # for (i = 0; i != 3; i++) s += i, s from storage: the overflow branch on s inside the loop
        # cannot be decided, and its panic leaves the loop for good: 4 header visits.
        blocks = [
            ("[]", [".effect (some 1) .sload [.const 0]"], ".jump 1"),
            (
                "[(3, [(0, .value 1), (5, .value 11)]), (4, [(0, .const 0), (5, .value 9)])]",
                [".pure 6 .eq [.value 4, .const 3]"],
                ".branch (.value 6) 2 3",
            ),
            ("[]", [".effect none .sstore [.const 0, .value 3]"], ".stop"),
            (
                "[]",
                [
                    ".pure 11 .add [.value 3, .value 4]",
                    ".pure 12 .lt [.value 11, .value 3]",
                ],
                ".branch (.value 12) 4 5",
            ),
            (
                "[]",
                [".effect none .mstore [.const 0, .const 0x4e487b71]"],
                ".revert (.const 28) (.const 36)",
            ),
            ("[]", [".pure 9 .add [.value 4, .const 1]"], ".jump 1"),
        ]
        self.assertEqual(certify.loop_bound(module(("f", blocks))), 4)

    def test_undecided_branch_to_a_normal_end_inside_the_loop_is_refused(self):
        # The same loop with the overflow branch's target a stop: it is not a revert, so the walk
        # cannot tell the iterations apart from an early exit and refuses.
        blocks = [
            ("[]", [".effect (some 1) .sload [.const 0]"], ".jump 1"),
            (
                "[(3, [(0, .value 1), (5, .value 11)]), (4, [(0, .const 0), (5, .value 9)])]",
                [".pure 6 .eq [.value 4, .const 3]"],
                ".branch (.value 6) 2 3",
            ),
            ("[]", [".effect none .sstore [.const 0, .value 3]"], ".stop"),
            (
                "[]",
                [
                    ".pure 11 .add [.value 3, .value 4]",
                    ".pure 12 .lt [.value 11, .value 3]",
                ],
                ".branch (.value 12) 4 5",
            ),
            ("[]", [], ".stop"),
            ("[]", [".pure 9 .add [.value 4, .const 1]"], ".jump 1"),
        ]
        with self.assertRaises(cutpoints.Unsupported) as e:
            certify.loop_bound(module(("f", blocks)))
        self.assertIn("inside a loop", str(e.exception))

    def test_too_many_iterations_are_refused(self):
        with self.assertRaises(cutpoints.Unsupported) as e:
            certify.loop_bound(module(("f", counted(certify.VISIT_CAP + 5))))
        self.assertIn("iterations", str(e.exception))

    def test_calls_multiply(self):
        text = module(("f", counted(1))).replace(
            ".heapFloor 85 128", ".call (some 7) 1 []"
        )
        self.assertEqual(certify.loop_bound(text), 2 * 2)


STAGES = """namespace SolarTV.Milestone.X

theorem n_mir_to_evmir (o : Oracle) : Stage (mirSem o) (evmirSem o) stage0 evm4 anyCall :=
  mir_to_evmir_certified o anyCall compilation ⟨⟩ (sched_certified o)
    trivial
{within}
end SolarTV.Milestone.X
"""

WITHIN = """
theorem evm4_ends_within (o : Oracle) : ∀ call, anyCall call →
    (EVM.Program.run o evm4 call 40).isSome = true :=
  fun call _ => evm4_ends o call
"""


class LastStage(unittest.TestCase):
    def test_cut_points_with_fixed_fuel(self):
        st = shape_gen.last_stage(STAGES.format(within=WITHIN))
        self.assertEqual((st["last"], st["fuel"], st["first"]), ("evm4", 40, "stage0"))
        self.assertEqual(st["ends_within"], "evm4_ends_within")
        self.assertEqual(
            shape_gen.ends_term(st, "E", "o", "    "),
            "SolarTV.Milestone.X.evm4_ends_within o call trivial",
        )

    def test_cut_points_without_fixed_fuel_refuse(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            shape_gen.last_stage(STAGES.format(within=""))
        self.assertIn("no fixed fuel", err.getvalue())

    def test_fixed_fuel_of_another_program_refuses(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            shape_gen.last_stage(STAGES.format(within=WITHIN.replace("evm4", "evm3")))
        self.assertIn("not of the composition's target", err.getvalue())


if __name__ == "__main__":
    unittest.main()
