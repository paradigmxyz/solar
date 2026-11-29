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
}
