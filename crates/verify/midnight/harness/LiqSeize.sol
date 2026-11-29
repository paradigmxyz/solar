// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD, ORACLE_PRICE_SCALE, maxLif} from "../src/libraries/ConstantsLib.sol";
import {CollateralParams} from "../src/interfaces/IMidnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";
import {LiqLemmas} from "./LiqLemmas.sol";
import {LiqSpec} from "./LiqSpec.sol";

/// Seizing lemmas of the liq area: what one liquidation does to the seized collateral's term of
/// LiqSpec.sum, over UtilsLib's opaque mulDivDown and mulDivUp (specs/Math.spec) with the proved
/// MulDivLemmas instances Certora's rules list as hints. c is the collateral before, s the seized
/// assets, p the price liquidate read, r the repaid units, lif the incentive factor and maxLif its
/// cap; seizedGiven says which of seizedAssets and repaidUnits the caller gave. Each lemma requires
/// what liquidate's own mulDiv calls established (their numerators fit), so a use discharges its
/// requires from the calls' contracts.
library LiqSeize {
    /// Multiplication is monotone on naturals.
    /// @custom:requires a <= c && b <= d
    /// @custom:ensures a * b <= c * d
    function mulLe(uint256 a, uint256 b, uint256 c, uint256 d) internal pure {}

    /// Bounds of maxLif for lltv <= WAD and cursor < WAD (created markets): WAD <= maxLif <= WAD^2 and
    /// lltv * maxLif <= WAD^2.
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:ensures maxLif(lltv, cursor) >= WAD && maxLif(lltv, cursor) <= WAD * WAD && lltv * maxLif(lltv, cursor) <= WAD * WAD
    function maxLifBounds(uint256 lltv, uint256 cursor) internal pure {
        /// @custom:use LiqSpec.lltvTimesMaxLif(lltv, cursor)
        /// @custom:use LiqLemmas.wadSquaredOverAtMostWad(WAD - UtilsLib.mulDivDown(cursor, WAD - lltv, WAD))
        return;
    }

    /// The repaid units cover the seized assets' value at lif: up(up(s, p, S), WAD, lif) <= r, with
    /// equality when the seized assets were given (r is computed from them), and by two round trips
    /// (InverseUpDown) when the repaid units were.
    /// @custom:requires lif >= WAD && lif <= WAD * WAD && r < 2 ** 128
    /// @custom:requires s * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif) <= r
    /// @custom:ensures !seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= UtilsLib.mulDivDown(r, lif, WAD)
    function repaidCovers(uint256 s, uint256 p, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        if (!seizedGiven) {
            /// @custom:use MulDivLemmas.mulDivDownDef(r, lif, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivInverseUpDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
            /// @custom:assert UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= UtilsLib.mulDivDown(r, lif, WAD)
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) * WAD <= r * lif
            /// @custom:use mulLe(r, lif, 2 ** 128, WAD * WAD)
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) * WAD + (lif - 1) <= type(uint256).max
            /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, UtilsLib.mulDivDown(r, lif, WAD), WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(r, lif, WAD), WAD, lif)
            /// @custom:use MulDivLemmas.axiomMathMulDivInverseUpDown(r, lif, WAD)
            return;
        }
    }

    /// LiqSpec.contribDown at the seized collateral drops by at most the repaid units (Healthiness'
    /// stayHealthyLiquidateSameBorrower: AddDownUp, MonotoneA, MonotoneBD with lltv * lif <= WAD^2).
    /// With p == 0 both terms are 0.
    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lltv <= WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor)
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribDown(c, p, lltv) <= LiqSpec.contribDown(c - s, p, lltv) + r
    function downDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        /// @custom:use maxLifBounds(lltv, cursor)
        /// @custom:use mulLe(lltv, lif, lltv, maxLif(lltv, cursor))
        /// @custom:assert lltv * lif <= WAD * WAD
        if (p == 0) {
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroB(c, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroB(c - s, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(lltv, WAD)
            return;
        }
        /// @custom:use mulLe(s, p, c, p)
        /// @custom:use mulLe(c - s, p, c, p)
        /// @custom:use repaidCovers(s, p, lif, r, seizedGiven)
        /// @custom:use MulDivLemmas.mulDivDownDef(c, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivDownDef(c - s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, p, ORACLE_PRICE_SCALE)
        /// @custom:assert UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= c * p / ORACLE_PRICE_SCALE + 1
        /// @custom:assert c * p / ORACLE_PRICE_SCALE + 1 <= 2 ** 140
        /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(c - s, s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneBD(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD, WAD, lif)
        return;
    }

    /// LiqSpec.contribUp at the seized collateral drops by at most the repaid units
    /// (RealizableBadDebtLiquidate's liquidateRealizesBadDebt: AddUpUp, MonotoneA, MonotoneD with
    /// lif <= maxLif). With p == 0 both terms are 0.
    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lltv <= WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor)
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribUp(c, p, lltv, cursor) <= LiqSpec.contribUp(c - s, p, lltv, cursor) + r
    function upDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        /// @custom:use maxLifBounds(lltv, cursor)
        if (p == 0) {
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c - s, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(lltv, cursor))
            return;
        }
        /// @custom:use mulLe(s, p, c, p)
        /// @custom:use mulLe(c - s, p, c, p)
        /// @custom:use repaidCovers(s, p, lif, r, seizedGiven)
        /// @custom:use MulDivLemmas.mulDivUpDef(c, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(c - s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, p, ORACLE_PRICE_SCALE)
        /// @custom:assert UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) <= 2 ** 140
        /// @custom:assert UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= 2 ** 141
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(c - s, s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneD(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif, maxLif(lltv, cursor))
        return;
    }

    /// At the repay cap (MaxRepaidHealthy's liquidateAtCapRestoresHealth): with the repaid units given
    /// and r >= up(g, WAD^2, WAD^2 - lif * lltv), the seized collateral's contribDown term drops by at
    /// most r - g (Certora's L1-L4: InverseUpDown, AddDownUp, MonotoneA, DownUpComposition, then
    /// RoundsUp and CeilLeOfMulGe). Stated under h, the hypotheses, so a use can sit where they may not hold.
    /// @custom:requires h ==> (s <= c && c < 2 ** 128 && r < 2 ** 128)
    /// @custom:requires h ==> (lltv < WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor))
    /// @custom:requires h ==> (c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max)
    /// @custom:requires h ==> (p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max)
    /// @custom:requires h ==> (s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p))
    /// @custom:requires h ==> (lif * lltv < WAD * WAD && g * (WAD * WAD) + (WAD * WAD - lif * lltv - 1) <= type(uint256).max)
    /// @custom:requires h ==> (r >= UtilsLib.mulDivUp(g, WAD * WAD, WAD * WAD - lif * lltv))
    /// @custom:ensures h ==> (LiqSpec.contribDown(c, p, lltv) + g <= LiqSpec.contribDown(c - s, p, lltv) + r)
    function capDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, uint256 g, bool h) internal pure {
        if (h) {
            /// @custom:use maxLifBounds(lltv, cursor)
            /// @custom:use mulLe(s, p, c, p)
            /// @custom:use mulLe(c - s, p, c, p)
            /// @custom:use repaidCovers(s, p, lif, r, false)
            /// @custom:use MulDivLemmas.mulDivDownDef(c, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.mulDivDownDef(c - s, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.mulDivDownDef(r, lif, WAD)
            /// @custom:assert UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE) <= 2 ** 140
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) <= 2 ** 190
            /// @custom:assert UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD) <= 2 ** 191
            /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD), lltv, 2 ** 191, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 191, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(r, lif, WAD), lltv, 2 ** 190, WAD)
            /// @custom:use mulLe(r, lif * lltv, 2 ** 128, WAD * WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(c - s, s, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD), lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(r, lif, WAD), lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownUpComposition(r, lif, lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpRoundsUp(g, WAD * WAD, WAD * WAD - lif * lltv)
            /// @custom:assert r * (WAD * WAD - lif * lltv) >= g * (WAD * WAD)
            /// @custom:use mulLe(r, WAD * WAD - lif * lltv, r, WAD * WAD)
            /// @custom:assert r >= g
            /// @custom:assert r * (lif * lltv) <= (r - g) * (WAD * WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivCeilLeOfMulGe(r, lif * lltv, WAD * WAD, r - g)
            return;
        }
    }

    /// One liquidation's effect on a bitmap sum: the collateral arrays c (before) and d (after) differ
    /// only at k, and the bitmap b2 after is b, or b with bit k cleared where d[k] == 0. The sum then
    /// changes by the change of k's term.
    /// @custom:requires k < 128 && k < ps.length && ps[k].lltv <= WAD && ps[k].liquidationCursor < WAD
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:requires b2 == b || (d[k] == 0 && b2 == UtilsLib.clearBit(b, k))
    /// @custom:ensures LiqSpec.sum(ps, d, b2, 128, up) + LiqSpec.t(ps, c, b, k, up) == LiqSpec.sum(ps, c, b, 128, up) + LiqSpec.t(ps, d, b, k, up)
    function seizeSum(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint128 b, uint128 b2, uint256 k, bool up) internal pure {
        /// @custom:use LiqSpec.collPoint(ps, c, d, b, k, 128, up)
        /// @custom:use LiqSpec.bitPoint(ps, d, b, k, 128, up)
        /// @custom:use maxLifBounds(ps[k].lltv, ps[k].liquidationCursor)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(ps[k].lltv, ps[k].liquidationCursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(ps[k].lltv, WAD)
        /// @custom:assert d[k] == 0 ==> LiqSpec.term(ps, d, k, up) == 0
        return;
    }
}
