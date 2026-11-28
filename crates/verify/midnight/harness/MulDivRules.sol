// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Certora's MulDiv.spec (helpers/MulDiv.sol), one function per rule under the rule's name.
///
/// The rules over uint256 call UtilsLib.mulDivDown and mulDivUp as the Certora rules call the
/// MulDiv helper: a path where a call reverts proves nothing, as a reverting call ends a Certora
/// rule's path. Each call is replaced by UtilsLib's contract (specs/Math.spec), which the run of
/// src/libraries/UtilsLib.sol proves against the code; the proofs here use only the definitional
/// lemmas MulDivLemmas.mulDivDownDef and mulDivUpDef.
///
/// The rules over mathint state ensures over int256 arguments of mathMulDivDown/mathMulDivUp,
/// which are Certora's definitions (0 when d == 0, else a * b / d and (a * b + d - 1) / d) in
/// unbounded spec arithmetic, with Solidity's division rounding towards zero.
/// @custom:broadcast-use MulDivLemmas.MulDivDef
contract MulDivRules {
    function mathMulDivDown(int256 a, int256 b, int256 d) internal pure returns (int256) {
        return d == 0 ? int256(0) : a * b / d;
    }

    function mathMulDivUp(int256 a, int256 b, int256 d) internal pure returns (int256) {
        return d == 0 ? int256(0) : (a * b + d - 1) / d;
    }

    // ------------------------------------------------------------ rules over uint256

    function mulDivZero(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(0, b, d);
        uint256 x2 = UtilsLib.mulDivUp(0, b, d);
        uint256 x3 = UtilsLib.mulDivDown(a, 0, d);
        uint256 x4 = UtilsLib.mulDivUp(a, 0, d);
        /// @custom:assert x1 == 0 && x2 == 0 && x3 == 0 && x4 == 0
    }

    function mulDivMonotoneA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a1, b, d);
        uint256 x2 = UtilsLib.mulDivDown(a2, b, d);
        uint256 y1 = UtilsLib.mulDivUp(a1, b, d);
        uint256 y2 = UtilsLib.mulDivUp(a2, b, d);
        /// @custom:assert a1 <= a2 ==> x1 <= x2
        /// @custom:assert a1 <= a2 ==> y1 <= y2
    }

    function mulDivMonotoneB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a, b1, d);
        uint256 x2 = UtilsLib.mulDivDown(a, b2, d);
        uint256 y1 = UtilsLib.mulDivUp(a, b1, d);
        uint256 y2 = UtilsLib.mulDivUp(a, b2, d);
        /// @custom:assert b1 <= b2 ==> x1 <= x2
        /// @custom:assert b1 <= b2 ==> y1 <= y2
    }

    function mulDivMonotoneD(uint256 a, uint256 b, uint256 d1, uint256 d2) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a, b, d1);
        uint256 x2 = UtilsLib.mulDivDown(a, b, d2);
        uint256 y1 = UtilsLib.mulDivUp(a, b, d1);
        uint256 y2 = UtilsLib.mulDivUp(a, b, d2);
        /// @custom:assert d1 <= d2 ==> x1 >= x2
        /// @custom:assert d1 <= d2 ==> y1 >= y2
    }

    function mulDivLipschitzA(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a1, b, d);
        uint256 x2 = UtilsLib.mulDivDown(a2, b, d);
        uint256 y1 = UtilsLib.mulDivUp(a1, b, d);
        uint256 y2 = UtilsLib.mulDivUp(a2, b, d);
        /// @custom:assert b <= d && a1 <= a2 ==> x2 - x1 <= a2 - a1
        /// @custom:assert b <= d && a1 <= a2 ==> y2 - y1 <= a2 - a1
    }

    function mulDivLipschitzB(uint256 a, uint256 b1, uint256 b2, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a, b1, d);
        uint256 x2 = UtilsLib.mulDivDown(a, b2, d);
        uint256 y1 = UtilsLib.mulDivUp(a, b1, d);
        uint256 y2 = UtilsLib.mulDivUp(a, b2, d);
        /// @custom:assert a <= d && b1 <= b2 ==> x2 - x1 <= b2 - b1
        /// @custom:assert a <= d && b1 <= b2 ==> y2 - y1 <= b2 - b1
    }

    function mulDivAddDownDown(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 x1 = UtilsLib.mulDivDown(a1, b, d);
        uint256 x2 = UtilsLib.mulDivDown(a2, b, d);
        uint256 x12 = UtilsLib.mulDivDown(a1plusa2, b, d);
        /// @custom:assert x1 + x2 <= x12
    }

    function mulDivAddDownDownTight(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 x12 = UtilsLib.mulDivDown(a1plusa2, b, d);
        uint256 x1 = UtilsLib.mulDivDown(a1, b, d);
        uint256 x2 = UtilsLib.mulDivDown(a2, b, d);
        /// @custom:assert x12 <= x1 + x2 + 1
    }

    function mulDivAddUpUp(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 y12 = UtilsLib.mulDivUp(a1plusa2, b, d);
        uint256 y1 = UtilsLib.mulDivUp(a1, b, d);
        uint256 y2 = UtilsLib.mulDivUp(a2, b, d);
        /// @custom:assert y12 <= y1 + y2
    }

    function mulDivAddUpUpTight(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 y1 = UtilsLib.mulDivUp(a1, b, d);
        uint256 y2 = UtilsLib.mulDivUp(a2, b, d);
        uint256 y12 = UtilsLib.mulDivUp(a1plusa2, b, d);
        /// @custom:assert y1 + y2 <= y12 + 1
    }

    function mulDivAddDownUp(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 x1 = UtilsLib.mulDivDown(a1, b, d);
        uint256 y2 = UtilsLib.mulDivUp(a2, b, d);
        uint256 x12 = UtilsLib.mulDivDown(a1plusa2, b, d);
        /// @custom:assert x1 + y2 >= x12
    }

    function mulDivAddUpDown(uint256 a1, uint256 a2, uint256 b, uint256 d) internal pure {
        uint256 a1plusa2 = a1 + a2;
        uint256 y1 = UtilsLib.mulDivUp(a1, b, d);
        uint256 x2 = UtilsLib.mulDivDown(a2, b, d);
        uint256 y12 = UtilsLib.mulDivUp(a1plusa2, b, d);
        /// @custom:assert y1 + x2 <= y12
    }

    function mulDivCommutative(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x1 = UtilsLib.mulDivDown(a, b, d);
        uint256 x2 = UtilsLib.mulDivDown(b, a, d);
        uint256 y1 = UtilsLib.mulDivUp(a, b, d);
        uint256 y2 = UtilsLib.mulDivUp(b, a, d);
        /// @custom:assert x1 == x2 && y1 == y2
    }

    function mulDivDownUpComposition(uint256 a, uint256 b, uint256 c, uint256 d) internal pure {
        uint256 bc = b * c;
        uint256 dSquared = d * d;
        uint256 lhs = UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), c, d);
        uint256 rhs = UtilsLib.mulDivUp(a, bc, dSquared);
        /// @custom:assert lhs <= rhs
    }

    function mulDivInverseDownUp(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(UtilsLib.mulDivUp(a, b, d), d, b);
        /// @custom:assert a <= x
    }

    function mulDivInverseUpDown(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 y = UtilsLib.mulDivUp(UtilsLib.mulDivDown(a, b, d), d, b);
        /// @custom:assert y <= a
    }

    function mulDivArgumentLesserThanDenominator(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert a <= d ==> x <= b
        /// @custom:assert a <= d ==> y <= b
        /// @custom:assert b <= d ==> x <= a
        /// @custom:assert b <= d ==> y <= a
    }

    function mulDivIdentity(uint256 a, uint256 x) internal pure {
        uint256 r1 = UtilsLib.mulDivDown(a, x, x);
        uint256 r2 = UtilsLib.mulDivUp(a, x, x);
        /// @custom:assert x != 0 ==> r1 == a
        /// @custom:assert x != 0 ==> r2 == a
    }

    function mulDivDownRoundsDown(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        /// @custom:assert x * d <= a * b
    }

    function mulDivDownTightBound(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        /// @custom:assert (x + 1) * d > a * b
    }

    function mulDivUpRoundsUp(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert y * d >= a * b
    }

    function mulDivUpGeqMulDivDown(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        /// @custom:assert y >= x
    }

    function mulDivUpTightBound(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert y > 0 ==> (y - 1) * d < a * b
    }

    function mulDivUpUpperBound(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert y * d <= a * b + d - 1
    }

    function mulDivCeilLeOfMulGe(uint256 a, uint256 b, uint256 d, uint256 bound) internal pure {
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert d != 0 && a * b <= bound * d ==> y <= bound
    }

    function mulDivResidualBound(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert a <= d && b <= d ==> a - x <= d - b
        /// @custom:assert a <= d && b <= d ==> a - y <= d - b
    }

    function mulDivEqMathMulDiv(uint256 a, uint256 b, uint256 d) internal pure {
        uint256 x = UtilsLib.mulDivDown(a, b, d);
        uint256 y = UtilsLib.mulDivUp(a, b, d);
        /// @custom:assert x == mathMulDivDown(a, b, d)
        /// @custom:assert y == mathMulDivUp(a, b, d)
    }

    /// mulDivDown reverts exactly when d == 0 or a * b >= 2^256.
    /// @custom:ensures d != 0 && a * b < 2 ** 256
    /// @custom:succeeds-if d != 0 && a * b < 2 ** 256
    function mulDivDownReverts(uint256 a, uint256 b, uint256 d) internal pure {
        UtilsLib.mulDivDown(a, b, d);
    }

    /// mulDivUp reverts exactly when d == 0 or a * b + d - 1 >= 2^256.
    /// @custom:ensures d != 0 && a * b + d - 1 < 2 ** 256
    /// @custom:succeeds-if d != 0 && a * b + d - 1 < 2 ** 256
    function mulDivUpReverts(uint256 a, uint256 b, uint256 d) internal pure {
        UtilsLib.mulDivUp(a, b, d);
    }

    // ------------------------------------------------------------ rules over mathint (int256 arguments)

    /// @custom:ensures d > 0 ==> mathMulDivDown(0, b, d) == 0 && mathMulDivUp(0, b, d) == 0
    /// @custom:ensures d > 0 ==> mathMulDivDown(a, 0, d) == 0 && mathMulDivUp(a, 0, d) == 0
    function mathMulDivZero(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && b >= 0 && d >= 0 && a1 <= a2 ==> mathMulDivDown(a1, b, d) <= mathMulDivDown(a2, b, d)
    /// @custom:ensures a1 >= 0 && b >= 0 && d >= 0 && a1 <= a2 ==> mathMulDivUp(a1, b, d) <= mathMulDivUp(a2, b, d)
    function mathMulDivMonotoneA(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b1 >= 0 && d >= 0 && b1 <= b2 ==> mathMulDivDown(a, b1, d) <= mathMulDivDown(a, b2, d)
    /// @custom:ensures a >= 0 && b1 >= 0 && d >= 0 && b1 <= b2 ==> mathMulDivUp(a, b1, d) <= mathMulDivUp(a, b2, d)
    function mathMulDivMonotoneB(int256 a, int256 b1, int256 b2, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && 0 < d1 && d1 <= d2 ==> mathMulDivDown(a, b, d1) >= mathMulDivDown(a, b, d2)
    /// @custom:ensures a >= 0 && b >= 0 && 0 < d1 && d1 <= d2 ==> mathMulDivUp(a, b, d1) >= mathMulDivUp(a, b, d2)
    function mathMulDivMonotoneD(int256 a, int256 b, int256 d1, int256 d2) internal pure {}

    /// @custom:ensures a >= 0 && b1 >= 0 && b2 >= 0 && d1 > 0 && d2 > 0 && b1 * d2 <= d1 * b2 ==> mathMulDivDown(a, b1, d1) <= mathMulDivDown(a, b2, d2)
    /// @custom:ensures a >= 0 && b1 >= 0 && b2 >= 0 && d1 > 0 && d2 > 0 && b1 * d2 <= d1 * b2 ==> mathMulDivUp(a, b1, d1) <= mathMulDivUp(a, b2, d2)
    function mathMulDivMonotoneBD(int256 a, int256 b1, int256 b2, int256 d1, int256 d2) internal pure {}

    /// @custom:ensures a1 >= 0 && b >= 0 && b <= d && a1 <= a2 ==> mathMulDivDown(a2, b, d) - mathMulDivDown(a1, b, d) <= a2 - a1
    /// @custom:ensures a1 >= 0 && b >= 0 && b <= d && a1 <= a2 ==> mathMulDivUp(a2, b, d) - mathMulDivUp(a1, b, d) <= a2 - a1
    function mathMulDivLipschitzA(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b1 >= 0 && a <= d && b1 <= b2 ==> mathMulDivDown(a, b2, d) - mathMulDivDown(a, b1, d) <= b2 - b1
    /// @custom:ensures a >= 0 && b1 >= 0 && a <= d && b1 <= b2 ==> mathMulDivUp(a, b2, d) - mathMulDivUp(a, b1, d) <= b2 - b1
    function mathMulDivLipschitzB(int256 a, int256 b1, int256 b2, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 && b >= 0 && d > 0 ==> mathMulDivDown(a1, b, d) + mathMulDivDown(a2, b, d) <= mathMulDivDown(a1 + a2, b, d)
    function mathMulDivAddDownDown(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 ==> mathMulDivDown(a1 + a2, b, d) <= mathMulDivDown(a1, b, d) + mathMulDivDown(a2, b, d) + 1
    function mathMulDivAddDownDownTight(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 ==> mathMulDivUp(a1 + a2, b, d) <= mathMulDivUp(a1, b, d) + mathMulDivUp(a2, b, d)
    function mathMulDivAddUpUp(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 && b >= 0 && d > 0 ==> mathMulDivUp(a1, b, d) + mathMulDivUp(a2, b, d) <= mathMulDivUp(a1 + a2, b, d) + 1
    function mathMulDivAddUpUpTight(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 ==> mathMulDivDown(a1, b, d) + mathMulDivUp(a2, b, d) >= mathMulDivDown(a1 + a2, b, d)
    function mathMulDivAddDownUp(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures a1 >= 0 && a2 >= 0 && b >= 0 && d > 0 ==> mathMulDivUp(a1, b, d) + mathMulDivDown(a2, b, d) <= mathMulDivUp(a1 + a2, b, d)
    function mathMulDivAddUpDown(int256 a1, int256 a2, int256 b, int256 d) internal pure {}

    /// @custom:ensures mathMulDivDown(a, b, d) == mathMulDivDown(b, a, d)
    /// @custom:ensures mathMulDivUp(a, b, d) == mathMulDivUp(b, a, d)
    function mathMulDivCommutative(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && c >= 0 && d > 0 ==> mathMulDivUp(mathMulDivDown(a, b, d), c, d) <= mathMulDivUp(a, b * c, d * d)
    function mathMulDivDownUpComposition(int256 a, int256 b, int256 c, int256 d) internal pure {}

    /// @custom:ensures b > 0 && d > 0 ==> a <= mathMulDivDown(mathMulDivUp(a, b, d), d, b)
    function mathMulDivInverseDownUp(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 ==> mathMulDivUp(mathMulDivDown(a, b, d), d, b) <= a
    function mathMulDivInverseUpDown(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && a <= d ==> mathMulDivDown(a, b, d) <= b && mathMulDivUp(a, b, d) <= b
    /// @custom:ensures a >= 0 && b >= 0 && b <= d ==> mathMulDivDown(a, b, d) <= a && mathMulDivUp(a, b, d) <= a
    function mathMulDivArgumentLesserThanDenominator(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && x > 0 ==> mathMulDivDown(a, x, x) == a && mathMulDivUp(a, x, x) == a
    function mathMulDivIdentity(int256 a, int256 x) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 ==> mathMulDivDown(a, b, d) * d <= a * b
    function mathMulDivDownRoundsDown(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 ==> (mathMulDivDown(a, b, d) + 1) * d > a * b
    function mathMulDivDownTightBound(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 ==> mathMulDivUp(a, b, d) * d >= a * b
    function mathMulDivUpRoundsUp(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures mathMulDivUp(a, b, d) >= mathMulDivDown(a, b, d)
    function mathMulDivUpGeqMulDivDown(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 && mathMulDivUp(a, b, d) > 0 ==> (mathMulDivUp(a, b, d) - 1) * d < a * b
    function mathMulDivUpTightBound(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 ==> mathMulDivUp(a, b, d) * d <= a * b + d - 1
    function mathMulDivUpUpperBound(int256 a, int256 b, int256 d) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && d > 0 && a * b <= bound * d ==> mathMulDivUp(a, b, d) <= bound
    function mathMulDivCeilLeOfMulGe(int256 a, int256 b, int256 d, int256 bound) internal pure {}

    /// @custom:ensures a >= 0 && b >= 0 && a <= d && b <= d ==> a - mathMulDivDown(a, b, d) <= d - b
    /// @custom:ensures a >= 0 && b >= 0 && a <= d && b <= d ==> a - mathMulDivUp(a, b, d) <= d - b
    function mathMulDivResidualBound(int256 a, int256 b, int256 d) internal pure {}
}
