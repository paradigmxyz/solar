// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD} from "../src/libraries/ConstantsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Lemmas of the liq area (health and liquidation), proved over UtilsLib's opaque mulDivDown and
/// mulDivUp (specs/Math.spec) with MulDivLemmas' definitions. Each requires every application it
/// names to return (d != 0 and the numerator fits in uint256).
/// LiqMulDiv: what the liquidate asserts (LiquidationProfitability, LiquidationBoundedByLIF) use.
/// @custom:group LiqMulDiv MulDivLemmas.axiomMathMulDivDownRoundsDown MulDivLemmas.axiomMathMulDivDownTightBound MulDivLemmas.axiomMathMulDivUpRoundsUp MulDivLemmas.axiomMathMulDivUpTightBound MulDivLemmas.axiomMathMulDivUpUpperBound MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB wadSquaredOverAtMostWad scaleUpAtLeast
library LiqLemmas {
    /// maxLif is at least WAD: WAD * WAD / d >= WAD for a denominator 0 < d <= WAD
    /// (ExactMath.spec's maxLifIsAtLeastWad, which LiquidationProfitability assumes).
    /// @custom:broadcast
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:requires d != 0 && d <= WAD
    /// @custom:ensures UtilsLib.mulDivDown(WAD, WAD, d) >= WAD
    function wadSquaredOverAtMostWad(uint256 d) internal pure {}

    /// Scaling by a factor of at least one (lif >= WAD) does not decrease: mulDivDown(r, lif, WAD) >= r.
    /// @custom:broadcast
    /// @custom:broadcast-use MulDivLemmas.mulDivDownDef
    /// @custom:requires lif >= WAD && r * lif <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(r, lif, WAD) >= r
    function scaleUpAtLeast(uint256 r, uint256 lif) internal pure {}
}
