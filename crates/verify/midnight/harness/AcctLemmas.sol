// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// mulDiv facts for the accounting area, applied with @custom:use at statements where the
/// application may not be evaluated (inside Midnight's `d > 0 ? ... : 0` guards, or before the
/// call returns): each carries its side conditions (d != 0, numerator in uint256, the case it
/// covers) as disjuncts of its ensures instead of requiring them. Each follows from MulDivLemmas'
/// definitions and lemmas (proved there) and is verified on its own here (targets.txt); none is
/// assumed.
library AcctLemmas {
    /// mulDivDown(a, 0, d) == 0 (ZeroB).
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:ensures d == 0 || b != 0 || UtilsLib.mulDivDown(a, b, d) == 0
    function mulDivDownZeroBGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivDown(0, b, d) == 0 (ZeroA).
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:ensures d == 0 || a != 0 || UtilsLib.mulDivDown(a, b, d) == 0
    function mulDivDownZeroAGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp(0, b, d) == 0 (ZeroA; the numerator d - 1 fits).
    /// @custom:broadcast-use MulDivLemmas.mulDivUpDef
    /// @custom:ensures d == 0 || a != 0 || UtilsLib.mulDivUp(a, b, d) == 0
    function mulDivUpZeroAGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivDown(a, d, d) == a where the numerator fits (Identity).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownIdentity
    /// @custom:ensures d == 0 || b != d || a * b > type(uint256).max || UtilsLib.mulDivDown(a, b, d) == a
    function mulDivDownIdentityGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivDown's definition where it returns.
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:ensures d == 0 || a * b > type(uint256).max || UtilsLib.mulDivDown(a, b, d) == a * b / d
    function mulDivDownDefGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// mulDivUp's definition where it returns.
    /// @custom:broadcast-use MulDivLemmas.mulDivUpDef
    /// @custom:ensures d == 0 || a * b + (d - 1) > type(uint256).max || UtilsLib.mulDivUp(a, b, d) == (a * b + (d - 1)) / d
    function mulDivUpDefGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// a <= d => mulDivUp(a, b, d) <= b where it returns (ArgumentLesserThanDenominatorA).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorA
    /// @custom:ensures d == 0 || a > d || a * b + (d - 1) > type(uint256).max || UtilsLib.mulDivUp(a, b, d) <= b
    function mulDivUpArgLeDenomAGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// b <= d => mulDivDown(a, b, d) <= a where it returns (ArgumentLesserThanDenominatorB).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB
    /// @custom:ensures d == 0 || b > d || a * b > type(uint256).max || UtilsLib.mulDivDown(a, b, d) <= a
    function mulDivDownArgLeDenomBGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// b <= d => mulDivUp(a, b, d) <= a where it returns (ArgumentLesserThanDenominatorB).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB
    /// @custom:ensures d == 0 || b > d || a * b + (d - 1) > type(uint256).max || UtilsLib.mulDivUp(a, b, d) <= a
    function mulDivUpArgLeDenomBGuarded(uint256 a, uint256 b, uint256 d) internal pure {}

    /// The settlement fee spread: with b = s + f, mulDiv(u, b, d) - mulDiv(u, s, d) lies between
    /// floor(u * f / d) and ceil(u * f / d), for mulDivDown and for mulDivUp, where they return.
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef MulDivLemmas.mulDivUpDef
    /// @custom:requires b == s + f
    /// @custom:ensures d == 0 || u * b > type(uint256).max || UtilsLib.mulDivDown(u, b, d) - UtilsLib.mulDivDown(u, s, d) >= u * f / d
    /// @custom:ensures d == 0 || u * b > type(uint256).max || UtilsLib.mulDivDown(u, b, d) - UtilsLib.mulDivDown(u, s, d) <= (u * f + d - 1) / d
    /// @custom:ensures d == 0 || u * b + (d - 1) > type(uint256).max || UtilsLib.mulDivUp(u, b, d) - UtilsLib.mulDivUp(u, s, d) >= u * f / d
    /// @custom:ensures d == 0 || u * b + (d - 1) > type(uint256).max || UtilsLib.mulDivUp(u, b, d) - UtilsLib.mulDivUp(u, s, d) <= (u * f + d - 1) / d
    function mulDivSpread(uint256 u, uint256 s, uint256 b, uint256 f, uint256 d) internal pure {
        /// @custom:assert u * b == u * s + u * f
        return;
    }

    /// b < d and a > 0 => mulDivDown(a, b, d) < a where it returns (the loss factor strictly grows
    /// when liquidate realizes bad debt).
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:ensures d == 0 || b >= d || a == 0 || a * b > type(uint256).max || UtilsLib.mulDivDown(a, b, d) < a
    function mulDivDownLtGuarded(uint256 a, uint256 b, uint256 d) internal pure {
        /// @custom:assert d == 0 || b >= d || a == 0 || a * b < a * d
        return;
    }

    /// A position's net credit after slashing to loss factor lf (the slashed credit minus the slashed
    /// pending fee; the accrued fee cancels), as NetCredit.spec's ACCT_NETF states it.
    /// @custom:opaque uninterpreted in specs, unfolded by reveal
    /// @custom:unbounded
    function netF(uint256 c, uint256 p, uint256 llf, uint256 lf) internal pure returns (uint256) {
        return (llf < 340282366920938463463374607431768211455 ? UtilsLib.mulDivDown(c, 340282366920938463463374607431768211455 - lf, 340282366920938463463374607431768211455 - llf) : 0)
            - (c > 0 ? p - UtilsLib.mulDivUp(p, c - (llf < 340282366920938463463374607431768211455 ? UtilsLib.mulDivDown(c, 340282366920938463463374607431768211455 - lf, 340282366920938463463374607431768211455 - llf) : 0), c) : 0);
    }

    /// Net credit does not grow when the loss factor grows: the slashed credit drops (mulDivDown
    /// monotone in b) by at least what the slashed pending fee drops (mulDivUp 1-Lipschitz in b for
    /// pending <= credit).
    /// @custom:broadcast
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownMonotoneB MulDivLemmas.axiomMathMulDivUpLipschitzB MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.mulDivDownDef MulDivLemmas.mulDivUpDef
    /// @custom:trigger netF(c, p, llf, lf1), netF(c, p, llf, lf2)
    /// @custom:requires llf <= lf1 && lf1 <= lf2 && lf2 <= 340282366920938463463374607431768211455
    /// @custom:requires p <= c && c < 2 ** 128
    /// @custom:ensures netF(c, p, llf, lf2) <= netF(c, p, llf, lf1)
    function netFMono(uint256 c, uint256 p, uint256 llf, uint256 lf1, uint256 lf2) internal pure {
        /// @custom:reveal netF(c, p, llf, lf1)
        /// @custom:reveal netF(c, p, llf, lf2)
        return;
    }
}
