// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD, ORACLE_PRICE_SCALE, maxLif} from "../src/libraries/ConstantsLib.sol";
import {CollateralParams} from "../src/interfaces/IMidnight.sol";
import {LiqSpec} from "./LiqSpec.sol";
import {LiqSeize} from "./LiqSeize.sol";

/// Non-vacuity of harness/LiqSeize.sol: each lemma claimed one unit tighter, under the same
/// requires and with the true lemma in hand. Each must fail.
library LiqSeizeWrong {
    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lltv <= WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor)
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribDown(c, p, lltv) < LiqSpec.contribDown(c - s, p, lltv) + r
    function downDropTight(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        /// @custom:use LiqSeize.downDrop(c, s, p, lltv, cursor, lif, r, seizedGiven)
        return;
    }

    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lif >= WAD && lif <= maxLif(lltv, cursor) && maxLif(lltv, cursor) <= WAD * WAD
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribUp(c, p, lltv, cursor) < LiqSpec.contribUp(c - s, p, lltv, cursor) + r
    function upDropTight(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        /// @custom:use LiqSeize.upDrop(c, s, p, lltv, cursor, lif, r, seizedGiven)
        return;
    }

    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lltv < WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor)
    /// @custom:requires c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:requires lif * lltv < WAD * WAD && g * (WAD * WAD) + (WAD * WAD - lif * lltv - 1) <= type(uint256).max
    /// @custom:requires r >= UtilsLib.mulDivUp(g, WAD * WAD, WAD * WAD - lif * lltv)
    /// @custom:ensures LiqSpec.contribDown(c, p, lltv) + g < LiqSpec.contribDown(c - s, p, lltv) + r
    function capDropTight(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, uint256 g) internal pure {
        /// @custom:use LiqSeize.capDrop(c, s, p, lltv, cursor, lif, r, g, true)
        return;
    }

    /// The cleared bit's term left out: wrong unless that term is 0.
    /// @custom:requires k < 128 && k < ps.length && ps[k].lltv <= WAD && ps[k].liquidationCursor < WAD
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:requires b2 == b || (d[k] == 0 && b2 == UtilsLib.clearBit(b, k))
    /// @custom:ensures LiqSpec.sum(ps, d, b2, 128, up) == LiqSpec.sum(ps, c, b, 128, up)
    function seizeSumNoTerm(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint128 b, uint128 b2, uint256 k, bool up) internal pure {
        /// @custom:use LiqSeize.seizeSum(ps, c, d, b, b2, k, up)
        return;
    }
}
