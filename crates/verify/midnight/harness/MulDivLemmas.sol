// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";

/// Certora's MulDivAxioms (certora/specs/MulDivAxioms.spec, and the two RoundsDownMultiply
/// axioms of SumOfCreditsAxiomatic.spec), proved as broadcast lemmas over UtilsLib's own
/// mulDivDown and mulDivUp, which specs/Math.spec makes opaque with an exact contract: a call
/// returns iff d != 0 and the numerator fits in uint256, and its result is the opaque
/// application. Each lemma requires d != 0 and the numerator of every application it names to
/// fit in uint256, which every application a returning call produces satisfies (Certora's
/// summaries apply the ghost only on those paths too). Without that, an application whose value
/// exceeds uint256 would make its revealed body contradict the opaque function's range.
///
/// Use: import this file in a harness and name lemmas with
/// `@custom:broadcast-use MulDivLemmas.<name>` or the groups below.
/// @custom:group MulDivDef mulDivDownDef mulDivUpDef
/// @custom:group MulDivAxioms axiomMathMulDivDownZeroA axiomMathMulDivUpZeroA axiomMathMulDivDownZeroB axiomMathMulDivUpZeroB axiomMathMulDivDownMonotoneA axiomMathMulDivUpMonotoneA axiomMathMulDivDownMonotoneB axiomMathMulDivUpMonotoneB axiomMathMulDivDownMonotoneD axiomMathMulDivUpMonotoneD axiomMathMulDivDownMonotoneBD axiomMathMulDivUpMonotoneBD axiomMathMulDivDownLipschitzA axiomMathMulDivUpLipschitzA axiomMathMulDivDownLipschitzB axiomMathMulDivUpLipschitzB axiomMathMulDivAddDownDown axiomMathMulDivAddDownDownTight axiomMathMulDivAddUpUp axiomMathMulDivAddUpUpTight axiomMathMulDivAddDownUp axiomMathMulDivAddUpDown axiomMathMulDivDownCommutative axiomMathMulDivUpCommutative axiomMathMulDivDownUpComposition axiomMathMulDivInverseDownUp axiomMathMulDivInverseUpDown axiomMathMulDivDownArgumentLesserThanDenominatorA axiomMathMulDivUpArgumentLesserThanDenominatorA axiomMathMulDivDownArgumentLesserThanDenominatorB axiomMathMulDivUpArgumentLesserThanDenominatorB axiomMathMulDivDownIdentity axiomMathMulDivUpIdentity axiomMathMulDivDownRoundsDown axiomMathMulDivDownTightBound axiomMathMulDivUpRoundsUp axiomMathMulDivUpGeqMulDivDown axiomMathMulDivUpTightBound axiomMathMulDivUpUpperBound axiomMathMulDivDownResidualBound axiomMathMulDivUpResidualBound axiomMathMulDivDownRoundsDownMultiply axiomMathMulDivDownRoundsDownMultiplySymm
library MulDivLemmas {
    /// The definition of mulDivDown where it returns: floor(x * y / d).
    /// @custom:broadcast
    /// @custom:requires d != 0 && x * y <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(x, y, d) == x * y / d
    function mulDivDownDef(uint256 x, uint256 y, uint256 d) internal pure {
        /// @custom:reveal UtilsLib.mulDivDown(x, y, d)
        return;
    }

    /// The definition of mulDivUp where it returns: floor((x * y + d - 1) / d).
    /// @custom:broadcast
    /// @custom:requires d != 0 && x * y + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(x, y, d) == (x * y + (d - 1)) / d
    function mulDivUpDef(uint256 x, uint256 y, uint256 d) internal pure {
        /// @custom:reveal UtilsLib.mulDivUp(x, y, d)
        return;
    }

    /// d > 0 => mulDivDown(0, b, d) == 0
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && 0 * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(0, b, d) == 0
    function axiomMathMulDivDownZeroA(uint256 b, uint256 d) internal pure {}

    /// d > 0 => mulDivUp(0, b, d) == 0
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && 0 * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(0, b, d) == 0
    function axiomMathMulDivUpZeroA(uint256 b, uint256 d) internal pure {}

    /// d > 0 => mulDivDown(a, 0, d) == 0
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * 0 <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, 0, d) == 0
    function axiomMathMulDivDownZeroB(uint256 a, uint256 d) internal pure {}

    /// d > 0 => mulDivUp(a, 0, d) == 0
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * 0 + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, 0, d) == 0
    function axiomMathMulDivUpZeroB(uint256 a, uint256 d) internal pure {}

    /// Monotone in the first argument.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a1, b, d), UtilsLib.mulDivDown(a2, b, d)
    /// @custom:requires a1 <= a2
    /// @custom:requires d != 0 && a1 * b <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a1, b, d) <= UtilsLib.mulDivDown(a2, b, d)
    function axiomMathMulDivDownMonotoneA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// Monotone in the first argument.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a1, b, d), UtilsLib.mulDivUp(a2, b, d)
    /// @custom:requires a1 <= a2
    /// @custom:requires d != 0 && a1 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a1, b, d) <= UtilsLib.mulDivUp(a2, b, d)
    function axiomMathMulDivUpMonotoneA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// Monotone in the second argument.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a, b1, d), UtilsLib.mulDivDown(a, b2, d)
    /// @custom:requires b1 <= b2
    /// @custom:requires d != 0 && a * b1 <= type(uint256).max
    /// @custom:requires d != 0 && a * b2 <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b1, d) <= UtilsLib.mulDivDown(a, b2, d)
    function axiomMathMulDivDownMonotoneB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {}

    /// Monotone in the second argument.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b1, d), UtilsLib.mulDivUp(a, b2, d)
    /// @custom:requires b1 <= b2
    /// @custom:requires d != 0 && a * b1 + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a * b2 + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b1, d) <= UtilsLib.mulDivUp(a, b2, d)
    function axiomMathMulDivUpMonotoneB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {}

    /// Antitone in the denominator.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a, b, d1), UtilsLib.mulDivDown(a, b, d2)
    /// @custom:requires 0 < d1 && d1 <= d2
    /// @custom:requires d1 != 0 && a * b <= type(uint256).max
    /// @custom:requires d2 != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d1) >= UtilsLib.mulDivDown(a, b, d2)
    function axiomMathMulDivDownMonotoneD(uint256 a, uint256 b, uint256 d1, uint256 d2) internal pure {}

    /// Antitone in the denominator.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b, d1), UtilsLib.mulDivUp(a, b, d2)
    /// @custom:requires 0 < d1 && d1 <= d2
    /// @custom:requires d1 != 0 && a * b + (d1 - 1) <= type(uint256).max
    /// @custom:requires d2 != 0 && a * b + (d2 - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d1) >= UtilsLib.mulDivUp(a, b, d2)
    function axiomMathMulDivUpMonotoneD(uint256 a, uint256 b, uint256 d1, uint256 d2) internal pure {}

    /// Monotone in the ratio b / d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a, b1, d1), UtilsLib.mulDivDown(a, b2, d2)
    /// @custom:requires d1 > 0 && d2 > 0 && b1 * d2 <= d1 * b2
    /// @custom:requires d1 != 0 && a * b1 <= type(uint256).max
    /// @custom:requires d2 != 0 && a * b2 <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b1, d1) <= UtilsLib.mulDivDown(a, b2, d2)
    function axiomMathMulDivDownMonotoneBD(uint256 a, uint256 b1, uint256 b2, uint256 d1, uint256 d2) internal pure {}

    /// Monotone in the ratio b / d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b1, d1), UtilsLib.mulDivUp(a, b2, d2)
    /// @custom:requires d1 > 0 && d2 > 0 && b1 * d2 <= d1 * b2
    /// @custom:requires d1 != 0 && a * b1 + (d1 - 1) <= type(uint256).max
    /// @custom:requires d2 != 0 && a * b2 + (d2 - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b1, d1) <= UtilsLib.mulDivUp(a, b2, d2)
    function axiomMathMulDivUpMonotoneBD(uint256 a, uint256 b1, uint256 b2, uint256 d1, uint256 d2) internal pure {}

    /// 1-Lipschitz in the first argument when b <= d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a1, b, d), UtilsLib.mulDivDown(a2, b, d)
    /// @custom:requires b <= d && a1 <= a2
    /// @custom:requires d != 0 && a1 * b <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a2, b, d) - UtilsLib.mulDivDown(a1, b, d) <= a2 - a1
    function axiomMathMulDivDownLipschitzA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// 1-Lipschitz in the first argument when b <= d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a1, b, d), UtilsLib.mulDivUp(a2, b, d)
    /// @custom:requires b <= d && a1 <= a2
    /// @custom:requires d != 0 && a1 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a2, b, d) - UtilsLib.mulDivUp(a1, b, d) <= a2 - a1
    function axiomMathMulDivUpLipschitzA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// 1-Lipschitz in the second argument when a <= d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a, b1, d), UtilsLib.mulDivDown(a, b2, d)
    /// @custom:requires a <= d && b1 <= b2
    /// @custom:requires d != 0 && a * b1 <= type(uint256).max
    /// @custom:requires d != 0 && a * b2 <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b2, d) - UtilsLib.mulDivDown(a, b1, d) <= b2 - b1
    function axiomMathMulDivDownLipschitzB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {}

    /// 1-Lipschitz in the second argument when a <= d.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b1, d), UtilsLib.mulDivUp(a, b2, d)
    /// @custom:requires a <= d && b1 <= b2
    /// @custom:requires d != 0 && a * b1 + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a * b2 + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b2, d) - UtilsLib.mulDivUp(a, b1, d) <= b2 - b1
    function axiomMathMulDivUpLipschitzB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {}

    /// Super-additivity of mulDivDown.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a1, b, d), UtilsLib.mulDivDown(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a1, b, d) + UtilsLib.mulDivDown(a2, b, d) <= UtilsLib.mulDivDown(a1 + a2, b, d)
    function axiomMathMulDivAddDownDown(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// floor((a1 + a2) * b / d) <= floor(a1 * b / d) + floor(a2 * b / d) + 1.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a1, b, d), UtilsLib.mulDivDown(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a1 + a2, b, d) <= UtilsLib.mulDivDown(a1, b, d) + UtilsLib.mulDivDown(a2, b, d) + 1
    function axiomMathMulDivAddDownDownTight(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// Sub-additivity of mulDivUp.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a1, b, d), UtilsLib.mulDivUp(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a1 + a2, b, d) <= UtilsLib.mulDivUp(a1, b, d) + UtilsLib.mulDivUp(a2, b, d)
    function axiomMathMulDivAddUpUp(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// ceil(a1 * b / d) + ceil(a2 * b / d) <= ceil((a1 + a2) * b / d) + 1.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a1, b, d), UtilsLib.mulDivUp(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a1, b, d) + UtilsLib.mulDivUp(a2, b, d) <= UtilsLib.mulDivUp(a1 + a2, b, d) + 1
    function axiomMathMulDivAddUpUpTight(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// floor(a1 * b / d) + ceil(a2 * b / d) >= floor((a1 + a2) * b / d).
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a1, b, d), UtilsLib.mulDivUp(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a1, b, d) + UtilsLib.mulDivUp(a2, b, d) >= UtilsLib.mulDivDown(a1 + a2, b, d)
    function axiomMathMulDivAddDownUp(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// ceil(a1 * b / d) + floor(a2 * b / d) <= ceil((a1 + a2) * b / d).
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a1, b, d), UtilsLib.mulDivDown(a2, b, d)
    /// @custom:requires a1 + a2 <= type(uint256).max
    /// @custom:requires d != 0 && a1 * b + (d - 1) <= type(uint256).max
    /// @custom:requires d != 0 && a2 * b <= type(uint256).max
    /// @custom:requires d != 0 && (a1 + a2) * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a1, b, d) + UtilsLib.mulDivDown(a2, b, d) <= UtilsLib.mulDivUp(a1 + a2, b, d)
    function axiomMathMulDivAddUpDown(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {}

    /// The first two arguments can be swapped.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(a, b, d)
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d) == UtilsLib.mulDivDown(b, a, d)
    function axiomMathMulDivDownCommutative(uint256 a, uint256 b, uint256 d) internal pure {}

    /// The first two arguments can be swapped.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b, d)
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) == UtilsLib.mulDivUp(b, a, d)
    function axiomMathMulDivUpCommutative(uint256 a, uint256 b, uint256 d) internal pure {}

    /// Rounding the first scaling down cannot increase a second scaling rounded up.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), c, d)
    /// @custom:requires b * c <= type(uint256).max && d * d <= type(uint256).max
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:requires d != 0 && (UtilsLib.mulDivDown(a, b, d)) * c + (d - 1) <= type(uint256).max
    /// @custom:requires (d * d) != 0 && a * (b * c) + (d * d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), c, d) <= UtilsLib.mulDivUp(a, b * c, d * d)
    function axiomMathMulDivDownUpComposition(uint256 a, uint256 b, uint256 c, uint256 d) internal pure {}

    /// a <= floor(ceil(a * b / d) * d / b).
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivDown(UtilsLib.mulDivUp(a, b, d), d, b)
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:requires b != 0 && (UtilsLib.mulDivUp(a, b, d)) * d <= type(uint256).max
    /// @custom:ensures a <= UtilsLib.mulDivDown(UtilsLib.mulDivUp(a, b, d), d, b)
    function axiomMathMulDivInverseDownUp(uint256 a, uint256 b, uint256 d) internal pure {}

    /// ceil(floor(a * b / d) * d / b) <= a.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), d, b)
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:requires b != 0 && (UtilsLib.mulDivDown(a, b, d)) * d + (b - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), d, b) <= a
    function axiomMathMulDivInverseUpDown(uint256 a, uint256 b, uint256 d) internal pure {}

    /// a <= d => mulDivDown(a, b, d) <= b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a <= d
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d) <= b
    function axiomMathMulDivDownArgumentLesserThanDenominatorA(uint256 a, uint256 b, uint256 d) internal pure {}

    /// a <= d => mulDivUp(a, b, d) <= b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a <= d
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) <= b
    function axiomMathMulDivUpArgumentLesserThanDenominatorA(uint256 a, uint256 b, uint256 d) internal pure {}

    /// b <= d => mulDivDown(a, b, d) <= a.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires b <= d
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d) <= a
    function axiomMathMulDivDownArgumentLesserThanDenominatorB(uint256 a, uint256 b, uint256 d) internal pure {}

    /// b <= d => mulDivUp(a, b, d) <= a.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires b <= d
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) <= a
    function axiomMathMulDivUpArgumentLesserThanDenominatorB(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivDown(a, x, x) == a.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires x != 0 && a * x <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, x, x) == a
    function axiomMathMulDivDownIdentity(uint256 a, uint256 x) internal pure {}

    /// mulDivUp(a, x, x) == a.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires x != 0 && a * x + (x - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, x, x) == a
    function axiomMathMulDivUpIdentity(uint256 a, uint256 x) internal pure {}

    /// mulDivDown(a, b, d) * d <= a * b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d) * d <= a * b
    function axiomMathMulDivDownRoundsDown(uint256 a, uint256 b, uint256 d) internal pure {}

    /// (mulDivDown(a, b, d) + 1) * d > a * b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures (UtilsLib.mulDivDown(a, b, d) + 1) * d > a * b
    function axiomMathMulDivDownTightBound(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp(a, b, d) * d >= a * b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) * d >= a * b
    function axiomMathMulDivUpRoundsUp(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp(a, b, d) >= mulDivDown(a, b, d).
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:trigger UtilsLib.mulDivUp(a, b, d)
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) >= UtilsLib.mulDivDown(a, b, d)
    function axiomMathMulDivUpGeqMulDivDown(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp(a, b, d) > 0 => (mulDivUp(a, b, d) - 1) * d < a * b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) > 0 ==> (UtilsLib.mulDivUp(a, b, d) - 1) * d < a * b
    function axiomMathMulDivUpTightBound(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp(a, b, d) * d <= a * b + d - 1.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) * d <= a * b + d - 1
    function axiomMathMulDivUpUpperBound(uint256 a, uint256 b, uint256 d) internal pure {}

    /// a * b <= bound * d => mulDivUp(a, b, d) <= bound. Not a broadcast lemma: `bound` appears in no application, so nothing can trigger it; apply it with @custom:use.
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a * b <= bound * d
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(a, b, d) <= bound
    function axiomMathMulDivCeilLeOfMulGe(uint256 a, uint256 b, uint256 d, uint256 bound) internal pure {}

    /// a, b <= d => a - mulDivDown(a, b, d) <= d - b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a <= d && b <= d
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures a - UtilsLib.mulDivDown(a, b, d) <= d - b
    function axiomMathMulDivDownResidualBound(uint256 a, uint256 b, uint256 d) internal pure {}

    /// a, b <= d => a - mulDivUp(a, b, d) <= d - b.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a <= d && b <= d
    /// @custom:requires d != 0 && a * b + (d - 1) <= type(uint256).max
    /// @custom:ensures a - UtilsLib.mulDivUp(a, b, d) <= d - b
    function axiomMathMulDivUpResidualBound(uint256 a, uint256 b, uint256 d) internal pure {}

    /// SumOfCreditsAxiomatic's form of RoundsDown (multiply(x, y) is x * y).
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, b, d) * d <= a * b
    function axiomMathMulDivDownRoundsDownMultiply(uint256 a, uint256 b, uint256 d) internal pure {}

    /// SumOfCreditsAxiomatic's symmetric form of RoundsDown.
    /// @custom:broadcast
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires d != 0 && a * b <= type(uint256).max
    /// @custom:ensures d * UtilsLib.mulDivDown(a, b, d) <= b * a
    function axiomMathMulDivDownRoundsDownMultiplySymm(uint256 a, uint256 b, uint256 d) internal pure {}

    /// UpResidualBound for a use inside `d > 0 ? ... : 0`: no d != 0 requirement, and d < 2^128
    /// makes the numerator fit. Not broadcast: apply with @custom:use.
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires a <= d && b <= d && d < 2 ** 128
    /// @custom:ensures d == 0 || a - UtilsLib.mulDivUp(a, b, d) <= d - b
    function axiomMathMulDivUpResidualBoundGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// DownArgumentLesserThanDenominatorB with the same guard. Not broadcast: apply with @custom:use.
    /// @custom:broadcast-use mulDivDownDef mulDivUpDef
    /// @custom:requires b <= d && a < 2 ** 128 && d < 2 ** 128
    /// @custom:ensures d == 0 || UtilsLib.mulDivDown(a, b, d) <= a
    function axiomMathMulDivDownArgumentLesserThanDenominatorBGuarded(uint256 a, uint256 b, uint256 d) internal pure {}
}
