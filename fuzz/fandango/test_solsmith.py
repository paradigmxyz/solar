#!/usr/bin/env python3

from __future__ import annotations

import random
import unittest

import solsmith


class SolSmithTests(unittest.TestCase):
    def test_each_feature_has_a_builder(self) -> None:
        features = [
            "arithmetic",
            "branch",
            "calldata-bytes",
            "loop",
            "mapping-write",
            "memory-array",
            "struct",
            "dynamic-array",
            "storage-array",
            "string-bytes",
            "packed-storage",
            "checked-arithmetic",
            "signed-arithmetic",
            "events",
            "custom-error",
            "abi-encode",
            "virtual-dispatch",
            "library-using",
        ]
        for feature in features:
            with self.subTest(feature=feature):
                program = solsmith.Generator(random.Random(1)).program_for_feature(
                    feature
                )
                self.assertIn(feature, program.features)
                self.assertIn("contract FandangoRuntime", program.source)

    def test_default_batch_covers_expanded_features(self) -> None:
        required = set(solsmith.DEFAULT_REQUIRED_FEATURES)
        programs = solsmith._generate_batch(
            solsmith.Generator(random.Random(1)), 16, required, 512
        )
        covered = set().union(*(program.features for program in programs))
        self.assertTrue(required.issubset(covered), sorted(required - covered))
        self.assertLessEqual(required, covered)

    def test_composes_multiple_features(self) -> None:
        generator = solsmith.Generator(random.Random(7), min_features=2, max_features=3)
        for _ in range(8):
            program = generator.program()
            self.assertGreaterEqual(len(program.features), 2, program.features)
            self.assertIn("contract FandangoRuntime", program.source)
            self.assertGreaterEqual(program.source.count("            {"), 2)

    def test_rejects_invalid_feature_range(self) -> None:
        with self.assertRaisesRegex(ValueError, "min_features"):
            solsmith.Generator(random.Random(1), min_features=0, max_features=1)
        with self.assertRaisesRegex(ValueError, "max_features"):
            solsmith.Generator(random.Random(1), min_features=3, max_features=2)


if __name__ == "__main__":
    unittest.main()
